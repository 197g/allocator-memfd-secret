# Changelog

## 2.0.0

- Now written against `core::alloc::Allocator`, not `allocator-api2`.
- Added feature `std`: exposes several traits for `Vec` and `Box` that make it easier for interact with these, when allocated with a secret backing storage, in a fashion that avoids exposing memory.


## 1.0.1

- Relaxed `allocator-api2` version requirements to be compatible with `0.2`,
  the version defined in `hashbrown` (the standard library by extension) as
  well as `bumpalo` and a few other allocators.
