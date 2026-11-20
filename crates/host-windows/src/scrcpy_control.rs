pub const TYPE_INJECT_KEYCODE: u8 = 0;
pub const TYPE_INJECT_TEXT: u8 = 1;
pub const TYPE_INJECT_TOUCH_EVENT: u8 = 2;
pub const TYPE_INJECT_SCROLL_EVENT: u8 = 3;
pub const TYPE_BACK_OR_SCREEN_ON: u8 = 4;
pub const TYPE_SET_CLIPBOARD: u8 = 9;

pub const ACTION_DOWN: u8 = 0;
pub const ACTION_UP: u8 = 1;
pub const ACTION_MOVE: u8 = 2;

pub const BUTTON_PRIMARY: i32 = 1;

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
}
