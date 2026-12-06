use super::*;

#[test]
fn memory_modules_use_populated_system_slots_and_configured_speed() {
    let mut array = [0; 15];
    array[..6].copy_from_slice(&[PHYSICAL_MEMORY_ARRAY, 15, 10, 0, 0, SYSTEM_MEMORY]);
    array[13] = 2;
    let mut populated = [0; 0x5C];
    populated[..6].copy_from_slice(&[MEMORY_DEVICE, 0x5C, 20, 0, 10, 0]);
    populated[12..14].copy_from_slice(&16384_u16.to_le_bytes());
    populated[14] = 0x0D;
    populated[0x20..0x22].copy_from_slice(&u16::MAX.to_le_bytes());
    populated[0x58..0x5c].copy_from_slice(&5600_u32.to_le_bytes());
    let empty = [MEMORY_DEVICE, 15, 21, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut raw = Vec::new();
    for record in [&array[..], &populated[..], &empty[..]] {
        raw.extend_from_slice(record);
        raw.extend_from_slice(&[0, 0]);
    }
    assert_eq!(
        parse(&raw),
        Some(MemoryModules {
            speed: Some(5600),
            slots: Some((1, 2)),
            form_factor: Some("SODIMM"),
        })
    );
    assert_eq!(parse(&raw[..20]), None);
}
