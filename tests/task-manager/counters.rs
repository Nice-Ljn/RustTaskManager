use super::*;

#[test]
fn process_counter_pid_parser_checks_decimal_and_overflow() {
    assert_eq!(decimal_pid(&[b'9' as u16, b'7' as u16]), Some(97));
    assert_eq!(decimal_pid(&[b'9' as u16; 10]), None);
    assert_eq!(decimal_pid(&[0x4e2d]), None);
}
