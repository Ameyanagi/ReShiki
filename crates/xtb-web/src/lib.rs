//! The optional xTB module. A dedicated Web Worker holds one molecular
//! session, or one job that drives its own session through the optimizer.
#![forbid(unsafe_code)]

#[cfg(all(feature = "engine", target_arch = "wasm32"))]
mod calculation;
#[cfg(any(test, all(feature = "engine", target_arch = "wasm32")))]
mod geometry;

#[cfg(target_arch = "wasm32")]
mod wire {
    use reshiki_xtb_worker::browser::{FramedWorker, HEAP_BYTES};
    use wasm_bindgen::prelude::*;

    #[global_allocator]
    static ALLOCATOR: reshiki_process_heap::BoundedHeap = reshiki_process_heap::BoundedHeap;

    #[wasm_bindgen(start)]
    pub fn start() {
        reshiki_process_heap::begin(HEAP_BYTES);
    }

    #[derive(Default)]
    #[wasm_bindgen]
    pub struct Protocol(FramedWorker);

    #[wasm_bindgen]
    impl Protocol {
        #[wasm_bindgen(constructor)]
        pub fn new() -> Self {
            Self::default()
        }

        pub fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, String> {
            self.0.exchange(frame)
        }

        #[wasm_bindgen(getter)]
        pub fn closed(&self) -> bool {
            self.0.is_closed()
        }
    }
}
