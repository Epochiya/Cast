use crate::BLOCK_SIZE;

/// One stage (or a whole chain) that works on 10 ms mono blocks in place.
///
/// Runs on the audio thread: implementations must not allocate, lock, block or log.
pub trait Processor: Send + 'static {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]);
}

/// Step 1 processor: leaves the audio untouched.
pub struct Passthrough;

impl Processor for Passthrough {
    fn process(&mut self, _block: &mut [f32; BLOCK_SIZE]) {}
}
