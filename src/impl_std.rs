use super::*;
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use core::{mem::MaybeUninit, range::Range};
use std::io::Error;

mod sealed {
    use crate::SecretArena;
    use alloc::{boxed::Box, sync::Arc, vec::Vec};

    pub trait Sealed {}

    impl Sealed for Vec<u8, &'_ SecretArena> {}
    impl Sealed for Vec<u8, Arc<SecretArena>> {}
    impl Sealed for Box<[core::mem::MaybeUninit<u8>], &'_ SecretArena> {}
    impl Sealed for Box<[core::mem::MaybeUninit<u8>], Arc<SecretArena>> {}
    impl Sealed for Box<[u8], &'_ SecretArena> {}
    impl Sealed for Box<[u8], Arc<SecretArena>> {}

    /// Allows us to constrain a method on a trait to a single `Self`.
    #[allow(dead_code)]
    pub trait IsSame<T: ?Sized> {}

    impl<T: ?Sized> IsSame<T> for T {}
}

/// Supplement for the `Read` trait, into containers backed by `SecretArena`.
///
/// The implementations here ensure several additional goals:
/// - Allocation failures are handled gracefully, returning an error instead of panicking.
/// - In case of a re-allocation, the old memory is also zeroed.
/// - We avoid temporary buffers and either instruct the OS to read directly into the target
///   mapping, or copy ourselves directly into it with a secure copy routine.
///
/// This should make it more ergonomic to avoid the use of `std::io::copy` and friends, that
/// introduce an intermediate buffer outside the control of the secret arena.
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

    /// Do exactly one write call to the file descriptor, passing the data in the specified range.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd;

    /// Write all data in the specified range to the file descriptor
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_range_to_fd<Fd>(&self, mut range: Range<usize>, fd: Fd) -> Result<(), Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let borrowed_fd = fd.as_fd();
        // Provoke panic.. Always returns `Ok(0)` and does not write anything.
        self.write_from_range_to_fd((range.end..range.end).into(), borrowed_fd)?;

        while !range.is_empty() {
            let written = self.write_from_range_to_fd(range, borrowed_fd)?;
            range.start += written;
        }

        Ok(())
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

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let data = &self[range];

        if data.is_empty() {
            return Ok(0);
        }

        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);
        let read_bytes = unsafe { libc::write(raw_fd, data.as_ptr().cast(), data.len()) };

        if read_bytes < 0 {
            return Err(Error::last_os_error());
        }

        assert!(
            read_bytes as usize <= data.len(),
            "os failure: wrote more bytes than requested"
        );

        Ok(read_bytes as usize)
    }
}

impl<'lt> SecretVec for Vec<u8, Arc<SecretArena>> {
    type Allocator = Arc<SecretArena>;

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

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let data = &self[range];

        if data.is_empty() {
            return Ok(0);
        }

        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);
        let read_bytes = unsafe { libc::write(raw_fd, data.as_ptr().cast(), data.len()) };

        if read_bytes < 0 {
            return Err(Error::last_os_error());
        }

        assert!(
            read_bytes as usize <= data.len(),
            "os failure: wrote more bytes than requested"
        );

        Ok(read_bytes as usize)
    }
}

pub trait SecretBoxInit: sealed::Sealed {
    type Allocator: core::alloc::Allocator;

    /// Fill the contents by data read from a file descriptor.
    ///
    /// This will steal the slice of the box on success, returning the memory instead in the result
    /// and making this box empty. On error, the box is kept as-is.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn init_from_fd<Fd>(this: &mut Self, fd: Fd) -> Result<Box<[u8], Self::Allocator>, Error>
    where
        Fd: std::os::fd::AsFd;
}

impl<'lt> SecretBoxInit for Box<[MaybeUninit<u8>], &'lt SecretArena> {
    type Allocator = &'lt SecretArena;

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn init_from_fd<Fd>(this: &mut Self, fd: Fd) -> Result<Box<[u8], Self::Allocator>, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let mut tail = this.as_mut();
        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);

        loop {
            if tail.is_empty() {
                break;
            }

            let read_bytes = unsafe { libc::read(raw_fd, tail.as_mut_ptr().cast(), tail.len()) };

            if read_bytes < 0 {
                return Err(Error::last_os_error());
            }

            let _ = tail.split_off_mut(..read_bytes as usize);
        }

        assert!(tail.is_empty());
        let empty = Box::new_in([], *Box::allocator(this));
        let boxed = core::mem::replace(this, empty);
        // SAFETY: We filled the box with valid data, so it is now initialized.
        Ok(unsafe { Box::<[_], _>::assume_init(boxed) })
    }
}

impl<'lt> SecretBoxInit for Box<[MaybeUninit<u8>], Arc<SecretArena>> {
    type Allocator = Arc<SecretArena>;

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn init_from_fd<Fd>(this: &mut Self, fd: Fd) -> Result<Box<[u8], Self::Allocator>, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let mut tail = this.as_mut();
        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);

        loop {
            if tail.is_empty() {
                break;
            }

            let read_bytes = unsafe { libc::read(raw_fd, tail.as_mut_ptr().cast(), tail.len()) };

            if read_bytes < 0 {
                return Err(Error::last_os_error());
            }

            let _ = tail.split_off_mut(..read_bytes as usize);
        }

        assert!(tail.is_empty());
        let empty = Box::new_in([], Box::allocator(this).clone());
        let boxed = core::mem::replace(this, empty);
        // SAFETY: We filled the box with valid data, so it is now initialized.
        Ok(unsafe { Box::<[_], _>::assume_init(boxed) })
    }
}

pub trait SecretBox: sealed::Sealed {
    type Allocator: core::alloc::Allocator;

    /// Take the allocated memory as a boxed UTF-8 string.
    ///
    /// Leaves this box with an empty slice on success, otherwise returns a UTF-8 validation error.
    fn take_as_boxed_utf8(
        this: &mut Self,
    ) -> Result<Box<str, Self::Allocator>, core::str::Utf8Error>;

    /// Do exactly one write call to the file descriptor, passing the data in the specified range.
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd;

    /// Write all data in the specified range to the file descriptor
    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_range_to_fd<Fd>(&self, mut range: Range<usize>, fd: Fd) -> Result<(), Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let borrowed_fd = fd.as_fd();
        // Provoke panic.. Always returns `Ok(0)` and does not write anything.
        self.write_from_range_to_fd((range.end..range.end).into(), borrowed_fd)?;

        while !range.is_empty() {
            let written = self.write_from_range_to_fd(range, borrowed_fd)?;
            range.start += written;
        }

        Ok(())
    }
}

impl<'lt> SecretBox for Box<[u8], &'lt SecretArena> {
    type Allocator = &'lt SecretArena;

    fn take_as_boxed_utf8(
        this: &mut Self,
    ) -> Result<Box<str, Self::Allocator>, core::str::Utf8Error>
    where
        Self: Sized,
    {
        let _validation = core::str::from_utf8(this.as_ref())?;
        // NOTE: This may shrink-to-fit. We'd really like our internally allocator to support this
        // without fuss. But it does not. So for now, this can panic. There's no good way to avoid
        // that right now..
        let empty = Box::new_in([], *Box::allocator(this));
        let boxed = core::mem::replace(this, empty);
        let (boxed, alloc) = Box::into_raw_with_allocator(boxed);
        // SAFETY: We validated the UTF-8 above. The new box refers to the same memory as the old
        // box which is still valid.
        Ok(unsafe { Box::<str, _>::from_raw_in(boxed as *mut str, alloc) })
    }

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let data = &self[range];

        if data.is_empty() {
            return Ok(0);
        }

        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);
        let read_bytes = unsafe { libc::write(raw_fd, data.as_ptr().cast(), data.len()) };

        if read_bytes < 0 {
            return Err(Error::last_os_error());
        }

        assert!(
            read_bytes as usize <= data.len(),
            "os failure: wrote more bytes than requested"
        );

        Ok(read_bytes as usize)
    }
}

impl<'lt> SecretBox for Box<[u8], Arc<SecretArena>> {
    type Allocator = Arc<SecretArena>;

    fn take_as_boxed_utf8(
        this: &mut Self,
    ) -> Result<Box<str, Self::Allocator>, core::str::Utf8Error>
    where
        Self: Sized,
    {
        let _validation = core::str::from_utf8(this.as_ref())?;
        // NOTE: This may shrink-to-fit. We'd really like our internally allocator to support this
        // without fuss. But it does not. So for now, this can panic. There's no good way to avoid
        // that right now..
        let empty = Box::new_in([], Box::allocator(this).clone());
        let boxed = core::mem::replace(this, empty);
        let (boxed, alloc) = Box::into_raw_with_allocator(boxed);
        // SAFETY: We validated the UTF-8 above. The new box refers to the same memory as the old
        // box which is still valid.
        Ok(unsafe { Box::<str, _>::from_raw_in(boxed as *mut str, alloc) })
    }

    #[cfg(any(unix, target_os = "hermit", target_os = "wasi"))]
    fn write_from_range_to_fd<Fd>(&self, range: Range<usize>, fd: Fd) -> Result<usize, Error>
    where
        Fd: std::os::fd::AsFd,
    {
        let data = &self[range];

        if data.is_empty() {
            return Ok(0);
        }

        let borrowed_fd = fd.as_fd();
        let raw_fd = std::os::fd::AsRawFd::as_raw_fd(&borrowed_fd);
        let read_bytes = unsafe { libc::write(raw_fd, data.as_ptr().cast(), data.len()) };

        if read_bytes < 0 {
            return Err(Error::last_os_error());
        }

        assert!(
            read_bytes as usize <= data.len(),
            "os failure: wrote more bytes than requested"
        );

        Ok(read_bytes as usize)
    }
}
