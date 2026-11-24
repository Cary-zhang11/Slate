// scrcpy v5 控制协议消息构造（client -> server）与设备消息类型（server -> client）。
// 消息布局对齐 scrcpy control_msg 序列化格式。

pub const TYPE_INJECT_KEYCODE: u8 = 0;
pub const TYPE_INJECT_TEXT: u8 = 1;
pub const TYPE_INJECT_TOUCH_EVENT: u8 = 2;
pub const TYPE_INJECT_SCROLL_EVENT: u8 = 3;
pub const TYPE_BACK_OR_SCREEN_ON: u8 = 4;
pub const TYPE_EXPAND_NOTIFICATION_PANEL: u8 = 5;
pub const TYPE_EXPAND_SETTINGS_PANEL: u8 = 6;
pub const TYPE_COLLAPSE_PANELS: u8 = 7;
pub const TYPE_GET_CLIPBOARD: u8 = 8;
pub const TYPE_SET_CLIPBOARD: u8 = 9;
pub const TYPE_SET_SCREEN_POWER_MODE: u8 = 10;
pub const TYPE_ROTATE_DEVICE: u8 = 11;

pub const ACTION_DOWN: u8 = 0;
pub const ACTION_UP: u8 = 1;
pub const ACTION_MOVE: u8 = 2;

pub const BUTTON_PRIMARY: i32 = 1;
pub const BUTTON_NONE: i32 = 0;

// GET_CLIPBOARD 的 copy_key 取值
pub const COPY_KEY_NONE: u8 = 0;
pub const COPY_KEY_COPY: u8 = 1;
pub const COPY_KEY_CUT: u8 = 2;

// 设备 -> 主机消息类型（control socket 反向）
pub const DEVICE_MSG_TYPE_CLIPBOARD: u8 = 0;
pub const DEVICE_MSG_TYPE_ACK_CLIPBOARD: u8 = 1;

// 滚轮位移使用 16.16 定点数：1.0 == 1 << 16
pub const SCROLL_FIXED_POINT_ONE: i32 = 1 << 16;

pub fn inject_touch(
    action: u8,
    pointer_id: i64,
    x: i32,
    y: i32,
    screen_width: u16,
    screen_height: u16,
    pressure: u16,
    action_button: i32,
    buttons: i32,
) -> [u8; 32] {
    let mut message = [0u8; 32];
    message[0] = TYPE_INJECT_TOUCH_EVENT;
    message[1] = action;
    message[2..10].copy_from_slice(&pointer_id.to_be_bytes());
    message[10..14].copy_from_slice(&x.to_be_bytes());
    message[14..18].copy_from_slice(&y.to_be_bytes());
    message[18..20].copy_from_slice(&screen_width.to_be_bytes());
    message[20..22].copy_from_slice(&screen_height.to_be_bytes());
    message[22..24].copy_from_slice(&pressure.to_be_bytes());
    message[24..28].copy_from_slice(&action_button.to_be_bytes());
    message[28..32].copy_from_slice(&buttons.to_be_bytes());
    message
}

pub fn inject_keycode(action: u8, keycode: i32, repeat: i32, meta_state: i32) -> [u8; 14] {
    let mut message = [0u8; 14];
    message[0] = TYPE_INJECT_KEYCODE;
    message[1] = action;
    message[2..6].copy_from_slice(&keycode.to_be_bytes());
    message[6..10].copy_from_slice(&repeat.to_be_bytes());
    message[10..14].copy_from_slice(&meta_state.to_be_bytes());
    message
}

pub fn back_or_screen_on(action: u8) -> [u8; 2] {
    [TYPE_BACK_OR_SCREEN_ON, action]
}

pub fn inject_text(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut message = Vec::with_capacity(5 + bytes.len());
    message.push(TYPE_INJECT_TEXT);
    message.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    message.extend_from_slice(bytes);
    message
}

pub fn set_clipboard(text: &str, paste: bool) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut message = Vec::with_capacity(14 + bytes.len());
    message.push(TYPE_SET_CLIPBOARD);
    message.extend_from_slice(&0u64.to_be_bytes());
    message.push(if paste { 1 } else { 0 });
    message.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    message.extend_from_slice(bytes);
    message
}

// 滚轮注入（scrcpy 5.0.1，共 21 字节）：
//   type(1) x(i32) y(i32) w(u16) h(u16) hscroll(i16) vscroll(i16) buttons(i32)
// hscroll/vscroll 在线上是 i16 定点数：[-1.0, 1.0] 映射到 [-32768, 32767]，
// server 解码后再乘以 16 作为实际滚动量。
// 调用方仍传 16.16 定点（SCROLL_FIXED_POINT_ONE == 1.0），这里负责换算并钳位。
// 切勿改回 25 字节/i32：多出的字节会让 server 的消息读取器错位，
// 下一个"类型"字节非法即抛异常并关闭控制 socket（表现为操作中途控制通道突然断开）。
pub fn inject_scroll(
    x: i32,
    y: i32,
    screen_width: u16,
    screen_height: u16,
    hscroll: i32,
    vscroll: i32,
    buttons: i32,
) -> [u8; 21] {
    let wire = |value: i32| -> i16 {
        let scaled = (value as i64 * i16::MAX as i64) / SCROLL_FIXED_POINT_ONE as i64;
        scaled.clamp(i16::MIN as i64, i16::MAX as i64) as i16
    };
    let mut message = [0u8; 21];
    message[0] = TYPE_INJECT_SCROLL_EVENT;
    message[1..5].copy_from_slice(&x.to_be_bytes());
    message[5..9].copy_from_slice(&y.to_be_bytes());
    message[9..11].copy_from_slice(&screen_width.to_be_bytes());
    message[11..13].copy_from_slice(&screen_height.to_be_bytes());
    message[13..15].copy_from_slice(&wire(hscroll).to_be_bytes());
    message[15..17].copy_from_slice(&wire(vscroll).to_be_bytes());
    message[17..21].copy_from_slice(&buttons.to_be_bytes());
    message
}

pub fn expand_notification_panel() -> [u8; 1] {
    [TYPE_EXPAND_NOTIFICATION_PANEL]
}

pub fn expand_settings_panel() -> [u8; 1] {
    [TYPE_EXPAND_SETTINGS_PANEL]
}

pub fn collapse_panels() -> [u8; 1] {
    [TYPE_COLLAPSE_PANELS]
}

// 请求设备把当前剪贴板发回主机；copy_key 可先模拟一次复制/剪切。
pub fn get_clipboard(copy_key: u8) -> [u8; 2] {
    [TYPE_GET_CLIPBOARD, copy_key]
}

// 息屏/亮屏：on=true 点亮（NORMAL=2），false 熄灭（OFF=0）。
// 注意 1 是 DOZE（低功耗常显），用作"亮屏"会让屏幕停留在常显态，看似没息屏/又亮了。
pub fn set_screen_power_mode(on: bool) -> [u8; 2] {
    [TYPE_SET_SCREEN_POWER_MODE, if on { 2 } else { 0 }]
}

pub fn rotate_device() -> [u8; 1] {
    [TYPE_ROTATE_DEVICE]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_message_matches_v5_layout() {
        let message = inject_touch(
            ACTION_DOWN,
            7,
            120,
            340,
            1080,
            2340,
            0xffff,
            BUTTON_PRIMARY,
            BUTTON_PRIMARY,
        );
        assert_eq!(message.len(), 32);
        assert_eq!(message[0], 2);
        assert_eq!(message[1], 0);
        assert_eq!(&message[2..10], &7i64.to_be_bytes());
        assert_eq!(&message[10..14], &120i32.to_be_bytes());
        assert_eq!(&message[18..20], &1080u16.to_be_bytes());
        assert_eq!(&message[20..22], &2340u16.to_be_bytes());
        assert_eq!(&message[22..24], &0xffffu16.to_be_bytes());
    }

    #[test]
    fn key_and_back_messages_match_v5_layout() {
        let key = inject_keycode(ACTION_DOWN, 4, 0, 0);
        assert_eq!(key.len(), 14);
        assert_eq!(key[0], 0);
        assert_eq!(key[1], 0);
        assert_eq!(&key[2..6], &4i32.to_be_bytes());
        assert_eq!(back_or_screen_on(ACTION_DOWN), [4, 0]);
    }

    #[test]
    fn text_message_has_u32_be_length() {
        let message = inject_text("abc");
        assert_eq!(message, vec![1, 0, 0, 0, 3, b'a', b'b', b'c']);
    }

    #[test]
    fn set_clipboard_message_matches_v5_layout() {
        let message = set_clipboard("测试", true);
        assert_eq!(message[0], 9);
        assert_eq!(&message[1..9], &0u64.to_be_bytes());
        assert_eq!(message[9], 1);
        assert_eq!(&message[10..14], &6u32.to_be_bytes());
        assert_eq!(&message[14..], "测试".as_bytes());
    }

    #[test]
    fn scroll_message_matches_v5_layout() {
        let message = inject_scroll(50, 60, 1080, 2340, 0, SCROLL_FIXED_POINT_ONE, BUTTON_NONE);
        // scrcpy 5.0.1 的 scroll 恰好 21 字节；25 字节会使 server 读取器错位并关闭控制通道。
        assert_eq!(message.len(), 21);
        assert_eq!(message[0], 3);
        assert_eq!(&message[1..5], &50i32.to_be_bytes());
        assert_eq!(&message[5..9], &60i32.to_be_bytes());
        assert_eq!(&message[9..11], &1080u16.to_be_bytes());
        assert_eq!(&message[11..13], &2340u16.to_be_bytes());
        assert_eq!(&message[13..15], &0i16.to_be_bytes());
        assert_eq!(&message[15..17], &i16::MAX.to_be_bytes());
        assert_eq!(&message[17..21], &0i32.to_be_bytes());
    }

    #[test]
    fn scroll_wire_value_is_clamped_to_i16() {
        let message = inject_scroll(0, 0, 1, 1, i32::MIN, i32::MAX, BUTTON_NONE);
        assert_eq!(&message[13..15], &i16::MIN.to_be_bytes());
        assert_eq!(&message[15..17], &i16::MAX.to_be_bytes());
    }

    #[test]
    fn simple_control_messages_match_v5_layout() {
        assert_eq!(expand_notification_panel(), [5]);
        assert_eq!(expand_settings_panel(), [6]);
        assert_eq!(collapse_panels(), [7]);
        assert_eq!(get_clipboard(COPY_KEY_COPY), [8, 1]);
        assert_eq!(set_screen_power_mode(true), [10, 2]);
        assert_eq!(set_screen_power_mode(false), [10, 0]);
        assert_eq!(rotate_device(), [11]);
    }
}
