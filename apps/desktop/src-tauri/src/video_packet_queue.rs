//! Single-producer H.264 queue. The decoder can only resume from a complete
//! configuration/keyframe boundary, never from a delta in an abandoned chain.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub packets: usize,
    pub bytes: usize,
    pub age: Duration,
}

#[derive(Clone)]
pub(crate) struct Packet {
    pub config: bool,
    pub key: bool,
    pub pts: i64,
    pub data: Vec<u8>,
    pub queued_at: Instant,
}

#[derive(Default)]
struct State {
    packets: VecDeque<Packet>,
    bytes: usize,
    config: Option<Packet>,
    synced: bool,
    resyncs: u64,
    recovery: Option<(Instant, Instant)>,
    closed: bool,
}

impl State {
    fn clear_chain(&mut self) {
        self.packets.clear();
        self.bytes = 0;
        self.synced = false;
        self.recovery = None;
    }

    fn enqueue(&mut self, packet: Packet) {
        self.bytes += packet.data.len();
        self.packets.push_back(packet);
    }
}

struct Queue {
    limits: Limits,
    state: Mutex<State>,
    ready: Condvar,
}

pub(crate) struct Sender(Arc<Queue>);
pub(crate) struct Receiver(Arc<Queue>);

/// Reject overlap and replay. Tauri can retry a command over its compatibility
/// protocol if fetch succeeded on the host but failed on the WebView side.
#[derive(Default)]
pub(crate) struct ReadCursor(Mutex<u64>);

pub(crate) struct ReadClaim<'a>(MutexGuard<'a, u64>);

impl ReadCursor {
    pub(crate) fn claim(&self, index: u64) -> Result<ReadClaim<'_>, &'static str> {
        let next = self.0.try_lock().map_err(|_| "a Web video read is already pending")?;
        if *next != index {
            return Err("Web video read was replayed or skipped");
        }
        Ok(ReadClaim(next))
    }
}

impl ReadClaim<'_> {
    pub(crate) fn advance(mut self) -> Result<(), &'static str> {
        *self.0 = self.0.checked_add(1).ok_or("Web video read index exhausted")?;
        Ok(())
    }
}

pub(crate) fn channel(limits: Limits) -> (Sender, Receiver) {
    assert!(limits.packets >= 2, "config and key need two slots");
    let queue = Arc::new(Queue {
        limits,
        state: Mutex::new(State::default()),
        ready: Condvar::new(),
    });
    (Sender(queue.clone()), Receiver(queue))
}

pub(crate) const MEDIA_IDLE: Duration = Duration::from_millis(500);
// The pinned scrcpy encoder defaults to a 10s I-frame interval. Give natural
// recovery a chance without restarting an otherwise healthy control session.
pub(crate) const MAX_ACTIVE_RECOVERY: Duration = Duration::from_secs(12);

impl Sender {
    pub(crate) fn push(&self, packet: Packet) -> Result<(), &'static str> {
        let limits = self.0.limits;
        let mut state = self.0.state.lock().map_err(|_| "video queue poisoned")?;
        if state.closed {
            return Err("video worker stopped");
        }
        if packet.data.len() > limits.bytes {
            return Err("video packet exceeds queue byte budget");
        }
        if packet.config {
            if state.config.as_ref().is_none_or(|old| old.data != packet.data) {
                state.clear_chain();
                state.config = Some(packet);
            }
            return Ok(());
        }
        let stale = state.packets.front().is_some_and(|old| {
            packet.queued_at.saturating_duration_since(old.queued_at) >= limits.age
        });
        if stale
            || state.packets.len() == limits.packets
            || state.bytes + packet.data.len() > limits.bytes
        {
            state.clear_chain();
            state.resyncs += 1;
        }
        if !state.synced {
            if let Some(config) = state.config.as_ref().filter(|_| packet.key) {
                if config.data.len() + packet.data.len() > limits.bytes {
                    return Err("video config and keyframe exceed queue byte budget");
                }
                let mut config = config.clone();
                config.queued_at = packet.queued_at;
                state.enqueue(config); // also resets the downstream decoder
                state.synced = true;
                state.recovery = None;
            } else {
                let now = packet.queued_at;
                let start = state.recovery
                    .filter(|&(_, last)| now.saturating_duration_since(last) < MEDIA_IDLE)
                    .map_or(now, |(start, _)| start);
                state.recovery = Some((start, now));
                return if now.saturating_duration_since(start) >= MAX_ACTIVE_RECOVERY {
                    Err("continuous video input without a decodable keyframe")
                } else {
                    Ok(())
                };
            }
        }
        state.enqueue(packet);
        self.0.ready.notify_one();
        Ok(())
    }

    pub(crate) fn resyncs(&self) -> u64 {
        self.0.state.lock().map_or(0, |state| state.resyncs)
    }
}
impl Drop for Sender {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.closed = true;
            self.0.ready.notify_one();
        }
    }
}

impl Receiver {
    pub(crate) fn pull_batch(
        &self,
        wait: Duration,
        max_packets: usize,
        soft_max_bytes: usize,
        mut on_packet: impl FnMut(&Packet),
    ) -> Result<Vec<u8>, &'static str> {
        const HEADER: usize = 1 + 8 + 4;
        debug_assert!(max_packets > 0);
        let state = self.0.state.lock().map_err(|_| "video queue poisoned")?;
        let (mut state, _) = self.0.ready
            .wait_timeout_while(state, wait, |s| !s.closed && s.packets.is_empty())
            .map_err(|_| "video queue poisoned")?;
        if state.closed {
            return Ok(vec![0]); // No response for a stopped/replaced request may paint.
        }
        if state.packets.is_empty() {
            return Ok(Vec::new()); // A static phone screen is not an error.
        }
        let mut packets = Vec::with_capacity(max_packets);
        let mut len = 0;
        while let Some(packet) = state.packets.front() {
            let next = len + HEADER + packet.data.len();
            if packets.len() == max_packets || (!packets.is_empty() && next > soft_max_bytes) {
                break;
            }
            let packet = state.packets.pop_front().expect("peeked video packet");
            state.bytes -= packet.data.len();
            packets.push(packet);
            len = next;
        }
        drop(state);
        let mut response = Vec::with_capacity(len);
        for packet in packets {
            on_packet(&packet);
            response.push(u8::from(packet.config) | (u8::from(packet.key) << 1));
            response.extend_from_slice(&packet.pts.to_le_bytes());
            response.extend_from_slice(&(packet.data.len() as u32).to_le_bytes());
            response.extend_from_slice(&packet.data);
        }
        Ok(response)
    }

    pub(crate) fn recv(&self) -> Option<Packet> {
        let mut state = self.0.state.lock().ok()?;
        loop {
            if let Some(packet) = state.packets.pop_front() {
                state.bytes -= packet.data.len();
                return Some(packet);
            }
            if state.closed {
                return None;
            }
            state = self.0.ready.wait(state).ok()?;
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.closed = true;
            state.clear_chain();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        packets: 4,
        bytes: 24,
        age: Duration::from_millis(100),
    };

    #[test]
    fn raw_read_cursor_refuses_replayed_or_concurrent_ipc_reads() {
        let cursor = super::ReadCursor::default();
        let first = cursor.claim(0).unwrap();
        assert!(cursor.claim(0).is_err());
        // On a failed read nothing has been delivered.
        drop(first);
        cursor.claim(0).unwrap().advance().unwrap();
        assert!(cursor.claim(0).is_err()); // Do not pop a second batch for an IPC replay.
        assert!(cursor.claim(2).is_err()); // Nor allow the client to skip ahead.
        assert!(cursor.claim(1).is_ok());
    }

    fn packet(start: Instant, offset: u64, config: bool, key: bool, value: u8) -> Packet {
        Packet {
            config,
            key,
            pts: offset as i64 * 1000,
            data: vec![value; 4],
            queued_at: start + Duration::from_millis(offset),
        }
    }

    #[test]
    fn pull_returns_immediately_when_ready_and_preserves_order_at_batch_limits() {
        let (tx, rx) = channel(LIMITS);
        let now = Instant::now();
        tx.push(packet(now, 0, true, false, 7)).unwrap();
        tx.push(packet(now, 1, false, true, 1)).unwrap();
        tx.push(packet(now, 2, false, false, 2)).unwrap();
        let pull = |count, bytes| rx.pull_batch(Duration::ZERO, count, bytes, |_| {}).unwrap();
        let config_key = pull(8, 34);
        assert_eq!(config_key.len(), 34);
        assert_eq!(config_key[0], 1);
        assert_eq!(config_key[17], 2);
        assert_eq!(&config_key[18..26], &1000i64.to_le_bytes());
        assert_eq!(&config_key[26..30], &4u32.to_le_bytes());
        assert_eq!(&config_key[30..34], &[1; 4]);
        assert_eq!(pull(1, 1), [0, 208, 7, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 2, 2, 2, 2]);
        assert!(pull(1, 34).is_empty()); // quiet is not end-of-stream
        drop(tx);
        assert_eq!(pull(8, 34), [0]); // terminal marker, not a packet
    }

    #[test]
    fn stale_backlog_resumes_at_new_configuration_and_keyframe_only() {
        let (tx, rx) = channel(LIMITS);
        let start = Instant::now();
        tx.push(packet(start, 0, true, false, 7)).unwrap();
        tx.push(packet(start, 1, false, true, 1)).unwrap();
        tx.push(packet(start, 40, false, false, 2)).unwrap();
        tx.push(packet(start, 120, false, false, 3)).unwrap();
        assert_eq!(tx.resyncs(), 1);
        tx.push(packet(start, 125, false, false, 4)).unwrap();
        tx.push(packet(start, 130, false, true, 5)).unwrap();
        tx.push(packet(start, 140, false, false, 6)).unwrap();
        drop(tx);
        let out: Vec<_> = std::iter::from_fn(|| rx.recv()).collect();
        assert_eq!(out.iter().map(|p| p.data[0]).collect::<Vec<_>>(), [7, 5, 6]);
        assert!(out[0].config);
        assert!(out[1].key);
        assert_eq!(out[0].queued_at, out[1].queued_at);
    }

    #[test]
    fn normal_chain_preserves_order_and_repeated_config_does_not_reset_it() {
        let (tx, rx) = channel(LIMITS);
        let start = Instant::now();
        tx.push(packet(start, 0, true, false, 7)).unwrap();
        tx.push(packet(start, 1, false, true, 1)).unwrap();
        tx.push(packet(start, 2, true, false, 7)).unwrap();
        tx.push(packet(start, 4, false, false, 2)).unwrap();
        drop(tx);
        let out: Vec<_> = std::iter::from_fn(|| rx.recv()).map(|p| p.data[0]).collect();
        assert_eq!(out, [7, 1, 2]);
    }

    #[test]
    fn bytes_can_force_resync_before_count_or_age_limits() {
        let (tx, rx) = channel(Limits { bytes: 8, ..LIMITS });
        let start = Instant::now();
        tx.push(packet(start, 0, true, false, 7)).unwrap();
        tx.push(packet(start, 1, false, true, 1)).unwrap();
        tx.push(packet(start, 2, false, false, 2)).unwrap();
        assert_eq!(tx.resyncs(), 1);
        tx.push(packet(start, 3, false, true, 3)).unwrap();
        drop(tx);
        let out: Vec<_> = std::iter::from_fn(|| rx.recv()).map(|p| p.data[0]).collect();
        assert_eq!(out, [7, 3]);
    }

    #[test]
    fn new_config_replaces_old_backlog_even_before_it_overloads() {
        let (tx, rx) = channel(LIMITS);
        let start = Instant::now();
        tx.push(packet(start, 0, true, false, 7)).unwrap();
        tx.push(packet(start, 1, false, true, 1)).unwrap();
        tx.push(packet(start, 2, true, false, 8)).unwrap();
        tx.push(packet(start, 3, false, false, 2)).unwrap();
        tx.push(packet(start, 4, false, true, 3)).unwrap();
        drop(tx);
        let out: Vec<_> = std::iter::from_fn(|| rx.recv()).map(|p| p.data[0]).collect();
        assert_eq!(out, [8, 3]);
    }

    #[test]
    fn quiet_screen_does_not_reconnect_but_continued_delta_without_key_fails() {
        let (tx, _rx) = channel(LIMITS);
        let start = Instant::now();
        tx.push(packet(start, 0, true, false, 7)).unwrap();
        for millis in [1, 9000, 18000, 27000] {
            tx.push(packet(start, millis, false, false, 1)).unwrap();
        }
        for millis in (27300..39000).step_by(300) {
            tx.push(packet(start, millis, false, false, 1)).unwrap();
        }
        assert!(tx.push(packet(start, 39000, false, false, 1)).unwrap_err().contains("keyframe"));
    }

    #[test]
    fn pressure_is_checked_on_arrival_so_a_quiet_final_chain_can_still_paint() {
        let (tx, rx) = channel(LIMITS);
        let now = Instant::now();
        let past = now - Duration::from_secs(1);
        tx.push(packet(past, 0, true, false, 7)).unwrap();
        tx.push(packet(past, 1, false, true, 1)).unwrap();
        // With no newer media, stale-by-clock is still the device's last image.
        assert_eq!(rx.recv().unwrap().data[0], 7);
        assert_eq!(rx.recv().unwrap().data[0], 1);
        assert_eq!(tx.resyncs(), 0);
    }


    #[test]
    fn worker_exit_is_not_reported_as_a_successful_enqueue() {
        let (tx, rx) = channel(LIMITS);
        drop(rx);
        assert!(tx.push(packet(Instant::now(), 0, true, false, 7)).is_err());
    }
}
