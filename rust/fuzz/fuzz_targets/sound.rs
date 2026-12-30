#![no_main]
// Pieces of sound as they come from the shared computer: the first byte of
// each says how long it is. One unpacker for all, as during a session.
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Ok(mut unpacker) = rdpv_sound::codec::Unpacker::new() else {
        return;
    };
    let mut rest = data;
    for _ in 0..16 {
        let Some((&len, after)) = rest.split_first() else {
            return;
        };
        let (piece, more) = after.split_at(usize::from(len).min(after.len()));
        rest = more;
        if let Ok(values) = unpacker.unpack(piece) {
            assert_eq!(values.len(), rdpv_sound::PIECE);
        }
    }
});
