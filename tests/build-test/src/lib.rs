#[cfg(test)]
mod tests {
    use std::ffi::{c_char, CStr};

    unsafe extern "C" {
        fn gpac_smoke() -> i32;
        fn gf_gpac_version() -> *const c_char;
        fn gf_gpac_abi_major() -> u32;
        fn gf_gpac_abi_minor() -> u32;
    }

    #[test]
    fn release_and_abi() {
        let (version, minor) = if cfg!(feature = "gpac-26-02") {
            ("26.02-rev118e60a905878e56dc4f9c5b309143c5f447c702", 5)
        } else {
            ("26.07-reva07cbfff238a331233e11e916f9fb185d5da8604", 21)
        };
        unsafe {
            assert_eq!(CStr::from_ptr(gf_gpac_version()).to_str().unwrap(), version);
            assert_eq!(gf_gpac_abi_major(), 16);
            assert_eq!(gf_gpac_abi_minor(), minor);
        }
    }

    #[test]
    fn public_headers_link_and_run() {
        assert_eq!(unsafe { gpac_smoke() }, 0);
    }
}
