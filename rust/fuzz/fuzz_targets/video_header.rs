#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| rdpv_media::fuzz_video_header(data));
