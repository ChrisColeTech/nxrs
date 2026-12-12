// The F7 writer on macOS (included by rec.rs): an honest refusal. Recording to H.264/AAC MP4 has no macOS backend
// yet (docs/43 §5, P2-M9: AVFoundation's AVAssetWriter is the plan); until it lands, `start` fails in `Writer::new`
// and the F7 path that already handles "the H.264 writer could not start" logs the reason and stops cleanly. The
// clock, frame numbering and interleaving rules rec.rs owns are unchanged, so the field surface mirrors the other
// writers.

struct Writer {
    audio: Option<()>,
    width: u32,
    height: u32,
    fps: u32,
    /// Video frames written.
    frame: u64,
    /// Stereo frames of audio written.
    samples: u64,
}

impl Writer {
    unsafe fn new(
        _path: &std::path::Path,
        _width: u32,
        _height: u32,
        _fps: u32,
    ) -> Result<Writer, String> {
        Err(
            "recording has no macOS encoder yet (AVAssetWriter + VideoToolbox is not wired; docs/43 P2-M9)"
                .to_string(),
        )
    }

    unsafe fn write(&mut self, _f: &crate::capture::Frame) -> Result<(), String> {
        self.frame += 1;
        Ok(())
    }

    unsafe fn write_audio(&mut self, _draining: bool) -> Result<(), String> {
        AUDIO.lock().unwrap().clear();
        Ok(())
    }

    unsafe fn finish(self) -> Result<(), String> {
        Ok(())
    }
}