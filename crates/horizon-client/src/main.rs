//! Horizon: native Rust client for Minecraft Java Edition 26.3 gameplay.
#![forbid(unsafe_code)]

#[cfg(not(windows))]
compile_error!("This fork of Horizon supports Windows only.");

#[cfg(not(any(feature = "system-allocator", feature = "alloc-census")))]
#[global_allocator]
static ALLOCATOR: horizon_threads::Allocator = horizon_threads::ALLOCATOR;
#[cfg(all(feature = "alloc-census", not(feature = "system-allocator")))]
#[global_allocator]
static ALLOCATOR: horizon_threads::CensusAllocator = horizon_threads::CensusAllocator;

fn main() {
    horizon_core::release::init(
        option_env!("HORIZON_VERSION"),
        option_env!("HORIZON_NIGHTLY"),
    );
    horizon_client::entry::main();
}
