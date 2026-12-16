// File begin marker.
use allocator_memfd_secret::{SecretArena, SecretBox as _, SecretBoxInit as _, SecretVec as _};

#[test]
#[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
fn secret_vec_inplace() {
    let arena = SecretArena::new().unwrap();
    let file = std::fs::File::open("/dev/urandom").unwrap();

    let mut vec = Vec::<u8, _>::new_in(&arena);
    vec.reserve_exact(1024);

    let len = vec
        .extend_from_fd_inplace(&file)
        .expect("Failed to read from /dev/urandom");

    assert!(len > 0, "No bytes read from /dev/urandom");
    assert_eq!(vec.len(), len);

    vec.truncate(0);

    let len = vec
        .conclude_from_fd_inplace(&file)
        .expect("Failed to read from /dev/urandom");

    assert_eq!(len, vec.capacity());
    assert_eq!(vec.len(), vec.capacity());
}

#[test]
#[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
fn secret_vec() {
    let arena = SecretArena::new().unwrap();
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();

    let mut vec = Vec::<u8, _>::new_in(&arena);
    let initial_len = vec
        .extend_from_fd(&file)
        .expect("Failed to read from Cargo.toml");

    assert!(initial_len > 0, "No bytes read from Cargo.toml");
    assert_eq!(vec.len(), initial_len);

    vec.truncate(0);

    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/std.rs")).unwrap();
    let len = vec
        .conclude_from_fd(&file)
        .expect("Failed to read from Cargo.toml");

    assert_eq!(vec.len(), len);
    assert!(len >= initial_len);
    assert!(vec.ends_with(b"File EOF marker.\n"));
}

#[test]
#[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
fn secret_box() {
    let arena = SecretArena::new().unwrap();
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/std.rs")).unwrap();

    let uninit = [const { core::mem::MaybeUninit::<u8>::uninit() }; 128];
    let mut boxed: Box<[_], _> = Box::new_in(uninit, &arena);

    let mut initialized = Box::init_from_fd(&mut boxed, &file).expect("Failed to read enough data");
    assert!(initialized.starts_with(b"// File begin marker."));

    // There is no multi-byte character at the start of this file..
    let as_str = Box::take_as_boxed_utf8(&mut initialized).expect("Failed to convert to UTF-8");
    as_str.starts_with("// File begin marker.");
}

#[test]
fn utf8_validation() {
    let arena = SecretArena::new().unwrap();

    let mut string_data: Box<[u8], _> = Box::new_in(*b"Hello, world!", &arena);
    let str = Box::take_as_boxed_utf8(&mut string_data).expect("Failed to convert to UTF-8");

    assert_eq!(str.as_ref(), "Hello, world!");
    assert_eq!(string_data.len(), 0);
}

#[test]
fn failed_utf8_validation() {
    let arena = SecretArena::new().unwrap();

    let mut string_data: Box<[u8], _> = Box::new_in(*b"\xFF\xFF\xFF", &arena);
    let result = Box::take_as_boxed_utf8(&mut string_data);

    assert!(result.is_err(), "Expected UTF-8 validation to fail");
    assert_eq!(string_data.len(), 3);
}

// File EOF marker.
