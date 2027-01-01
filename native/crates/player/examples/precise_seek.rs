//! Test only, takes the generated 1280x720 CFR clip prepared by test.ps1.
#[path = "../src/hardware/reader.rs"]
mod reader;
fn main() -> windows::core::Result<()> {
    let (device, _, _, _) = mio_gpu::adapter::preferred()?;
    let source = std::path::PathBuf::from(std::env::var_os("MIO_SEEK_TEST").unwrap());
    let mut decoder = reader::Reader::open(&source, &device, 1280, 720, 60.)?;
    let first = decoder.next()?.expect("first");
    assert_eq!(first.pts, 0);
    drop(first);
    for target in [122u64, 160, 130, 0, 170, 221, 222, 70, 199, 200, 33, 42] {
        let start = std::time::Instant::now();
        decoder.reposition(target)?;
        let mut steps = 0;
        loop {
            let frame = decoder
                .next()?
                .unwrap_or_else(|| panic!("EOS at seek {target} after {steps}"));
            let mut desc = Default::default();
            let (texture, slice) = decoder.surface(&frame)?;
            unsafe { texture.GetDesc(&mut desc) }
            assert!(slice < desc.ArraySize);
            let index = (frame.pts as f64 * 60. / 1e7).round() as u64;
            steps += 1;
            if steps == 1 {
                eprint!("target {target}, start {index} ")
            }
            assert!(index <= target);
            if index == target {
                eprintln!("steps {steps}, {:?}", start.elapsed());
                break;
            }
            assert!(steps < 130);
        }
    }
    Ok(())
}
