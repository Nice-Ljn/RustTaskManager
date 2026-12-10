use super::*;

#[test]
fn disk_payload_reads_the_issuing_thread_and_transfer_size() {
    for (pointer_size, offset) in [(4, 40), (8, 48)] {
        let mut bytes = vec![0; offset + 4];
        bytes[8..12].copy_from_slice(&4096_u32.to_le_bytes());
        bytes[offset..].copy_from_slice(&51_u32.to_le_bytes());
        assert_eq!(disk_event(&bytes, 3, pointer_size), Some((51, 4096)));
        assert_eq!(disk_event(&bytes[..offset], 3, pointer_size), None);
        assert_eq!(disk_event(&bytes, 2, pointer_size), None);
        assert_eq!(disk_event(&bytes, 4, pointer_size), None);
    }
}
