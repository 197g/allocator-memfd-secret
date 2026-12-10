use super::*;
use std::{io::Error, vec::Vec};

mod sealed {
    pub trait Sealed {}

    impl Sealed for super::Vec<u8, &'_ crate::SecretArena> {}
}

/// Supplement for the `Read` trait, into containers backed by `SecretArena`.
///
/// The implementations here ensure several additional goals:
/// - Allocation failures are handled gracefully, returning an error instead of panicking.
/// - In case of a re-allocation, the old memory is also zeroed.
/// - We avoid temporary buffers and either instruct the OS to read directly into the target
///   mapping, or copy ourselves directly into it with a secure copy routine.
pub trait SecretVec: sealed::Sealed {
    type Allocator: core::alloc::Allocator;

    /// Read exactly once, into the spare capacity of the vector.
    ///
    /// Returns the number of bytes read.
    ///
    /// If you want to use this with a raw file descriptor, use [`BorrowedFd::borrow_raw`].
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn extend_from_fd_inplace<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd;

    /// Attempt to fill all the remaining capacity of the vector.
    ///
    /// On success, returns the number of bytes read. Returns an error if any of the reads fail. If
    /// the file is shorter than the remaining capacity, the vector remains partially filled.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn conclude_from_fd_inplace<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let borrowed_fd = fd.as_fd();
        let mut total = 0;

        while let Ok(n @ 1..) = self.extend_from_fd_inplace(borrowed_fd) {
            total += n;
        }

        Ok(total)
    }

    /// Read into the vector, reallocating if necessary.
    ///
    /// This will fail with `ErrorKind::OutOfMemory` if the vector cannot be reallocated to
    /// accommodate the read.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn extend_from_fd<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd;

    /// Read the rest of the file into the vector, reallocating if necessary.
    ///
    /// This will fail with `ErrorKind::OutOfMemory` if the vector cannot be reallocated to
    /// accommodate the read.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn conclude_from_fd<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let borrowed_fd = fd.as_fd();
        let mut total = 0;

        while let Ok(n @ 1..) = self.extend_from_fd(borrowed_fd) {
            total += n;
        }

        Ok(total)
    }
}

impl<'lt> SecretVec for Vec<u8, &'lt SecretArena> {
    type Allocator = &'lt SecretArena;

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn extend_from_fd_inplace<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let tail = self.spare_capacity_mut();

        if tail.is_empty() {
            return Ok(0);
        }

        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);
        let read_bytes = unsafe { libc::read(raw_fd, tail.as_mut_ptr().cast(), tail.len()) };

        if read_bytes < 0 {
            return Err(Error::last_os_error());
        }

        assert!(
            read_bytes as usize <= tail.len(),
            "os failure: read more bytes than requested"
        );

        let new_len = self.len() + read_bytes as usize;
        unsafe { self.set_len(new_len) };

        Ok(read_bytes as usize)
    }

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn extend_from_fd<Fd>(&mut self, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        const READ_SZ: usize = 8192;

        if self.len() == self.capacity() {
            self.try_reserve(READ_SZ)
                .map_err(|_| Error::from(std::io::ErrorKind::OutOfMemory))?;
        }

        self.extend_from_fd_inplace(fd)
    }
}
