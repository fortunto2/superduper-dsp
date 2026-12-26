struct Target;
impl sdsp_test_kit::PluginUnderTest for Target {
    type Plugin = superduper_space::SuperDuperSpace;
    const ID: &'static std::ffi::CStr = c"co.superduperai.space";
}

#[test]
fn transitions() {
    sdsp_test_kit::transitions::check::<Target>("space", superduper_space::PARAMS);
}

#[global_allocator]
static ALLOC: sdsp_test_kit::alloc::CountingAllocator = sdsp_test_kit::alloc::CountingAllocator;
