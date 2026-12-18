#![cfg(any(feature = "ffier-dynlookup", feature = "ffier-strong"))]
#![allow(dead_code)]

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::fd::{AsFd, AsRawFd};
    #[cfg(windows)]
    use std::os::windows::io::{AsHandle, AsRawHandle};

    fn init() {
        #[cfg(not(feature = "ffier-strong"))]
        {
            static INIT: std::sync::Once = std::sync::Once::new();
            INIT.call_once(|| unsafe {
                #[cfg(windows)]
                let library =
                    libloading::os::windows::Library::new(env!("FIXTURE_LIBRARY")).unwrap();
                #[cfg(unix)]
                let library = libloading::os::unix::Library::new(env!("FIXTURE_LIBRARY")).unwrap();
                ffier::set_library_handle(core::ptr::NonNull::new(library.into_raw() as *mut _))
                    .unwrap();
                ffier::set_load_policy(ffier::LoadPolicy::Explicit).unwrap();
            });
        }
        ffier::require(&[
            ffier::Symbol::WindowsHandlesHandleApiRaw,
            ffier::Symbol::WindowsHandlesHandleApiOptionalRaw,
            #[cfg(windows)]
            ffier::Symbol::WindowsHandlesHandleApiTakeSocket,
            ffier::Symbol::WindowsHandlesHandleApiTake,
            ffier::Symbol::WindowsHandlesHandleApiOptionalTake,
            ffier::Symbol::WindowsHandlesHandleApiFromReady,
            ffier::Symbol::WindowsHandlesConsoleBuilderNew,
            ffier::Symbol::WindowsHandlesConsoleBuilderAddTtyPort,
            ffier::Symbol::WindowsHandlesConsoleBuilderDestroy,
            ffier::Symbol::WindowsHandlesInitLog,
            ffier::Symbol::WindowsHandlesNewConsole,
            ffier::Symbol::WindowsHandlesReadySourceReadyIsValid,
        ])
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn owned_socket_roundtrip() {
        use std::net::UdpSocket;
        use std::os::windows::io::{AsRawSocket, OwnedSocket};

        init();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        let raw = socket.as_raw_socket();
        let returned: OwnedSocket = HandleApi::take_socket(socket.into());
        assert_eq!(returned.as_raw_socket(), raw);
        assert_eq!(UdpSocket::from(returned).local_addr().unwrap(), address);
    }

    #[test]
    fn borrowed_owned_and_optional_handles_roundtrip() {
        init();
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        #[cfg(windows)]
        {
            assert_eq!(HandleApi::raw(file.as_handle()), file.as_raw_handle());
            assert!(HandleApi::optional_raw(None).is_null());
            assert_eq!(
                HandleApi::optional_raw(Some(file.as_handle())),
                file.as_raw_handle()
            );
            let owned: std::os::windows::io::OwnedHandle = file.try_clone().unwrap().into();
            let raw = owned.as_raw_handle();
            let returned = HandleApi::take(owned);
            assert_eq!(returned.as_raw_handle(), raw);
            assert!(std::fs::File::from(returned).metadata().is_ok());
            let owned: std::os::windows::io::OwnedHandle = file.try_clone().unwrap().into();
            let raw = owned.as_raw_handle();
            let returned = HandleApi::optional_take(Some(owned)).unwrap();
            assert_eq!(returned.as_raw_handle(), raw);
            assert!(std::fs::File::from(returned).metadata().is_ok());
            assert_eq!(
                new_console().add_tty_port(file.as_handle()).unwrap(),
                file.as_raw_handle()
            );
        }
        #[cfg(unix)]
        {
            assert_eq!(HandleApi::raw(file.as_fd()), file.as_raw_fd());
            assert_eq!(HandleApi::optional_raw(None), -1);
            assert_eq!(
                HandleApi::optional_raw(Some(file.as_fd())),
                file.as_raw_fd()
            );
            let owned: std::os::fd::OwnedFd = file.try_clone().unwrap().into();
            let raw = owned.as_raw_fd();
            let returned = HandleApi::take(owned);
            assert_eq!(returned.as_raw_fd(), raw);
            assert!(std::fs::File::from(returned).metadata().is_ok());
            let owned: std::os::fd::OwnedFd = file.try_clone().unwrap().into();
            let raw = owned.as_raw_fd();
            let returned = HandleApi::optional_take(Some(owned)).unwrap();
            assert_eq!(returned.as_raw_fd(), raw);
            assert!(std::fs::File::from(returned).metadata().is_ok());
            assert_eq!(
                new_console().add_tty_port(file.as_fd()).unwrap(),
                file.as_raw_fd()
            );
        }
        assert!(HandleApi::optional_take(None).is_none());
        assert!(!init_log(None));
    }

    /// A `wchar_t` path becomes an owned path, freed through the library.
    #[test]
    #[cfg(windows)]
    fn wide_path_becomes_an_owned_path() {
        init();
        #[cfg(not(feature = "ffier-strong"))]
        ffier::require(&[
            ffier::Symbol::WindowsHandlesPathFromWide,
            ffier::Symbol::WindowsHandlesPathFree,
        ])
        .unwrap();
        let wide: Vec<u16> = r"C:\Temp\ffier plane".encode_utf16().collect();
        let path = path_from_wide(&wide);
        assert_eq!(&*path, std::path::Path::new(r"C:\Temp\ffier plane"));
        let empty = path_from_wide(&[]);
        assert_eq!(&*empty, std::path::Path::new(""));
    }

    #[test]
    fn callback_returns_a_handle_borrowed_from_its_owner() {
        init();
        struct ReadyFile(std::fs::File);
        impl ReadySource for ReadyFile {
            #[cfg(unix)]
            fn ready(&self) -> std::os::fd::BorrowedFd<'_> {
                self.0.as_fd()
            }
            #[cfg(windows)]
            fn ready(&self) -> std::os::windows::io::BorrowedHandle<'_> {
                self.0.as_handle()
            }
        }
        let callback = ReadyFile(std::fs::File::open(std::env::current_exe().unwrap()).unwrap());
        #[cfg(unix)]
        assert_eq!(HandleApi::from_ready(&callback), callback.0.as_raw_fd());
        #[cfg(windows)]
        assert_eq!(HandleApi::from_ready(&callback), callback.0.as_raw_handle());
        assert!(callback.0.metadata().is_ok());
    }
}

#[cfg(all(test, feature = "ffier-dynlookup", not(feature = "ffier-strong")))]
#[allow(dead_code)]
mod lazy_client {
    include!(concat!(env!("OUT_DIR"), "/generated.rs"));

    #[test]
    fn default_lazy_policy_loads_from_explicit_native_handle() {
        unsafe {
            #[cfg(windows)]
            let library = libloading::os::windows::Library::new(env!("FIXTURE_LIBRARY")).unwrap();
            #[cfg(unix)]
            let library = libloading::os::unix::Library::new(env!("FIXTURE_LIBRARY")).unwrap();
            ffier::set_library_handle(core::ptr::NonNull::new(library.into_raw() as *mut _))
                .unwrap();
        }
        assert!(!init_log(None));
        assert!(ffier::set_load_policy(ffier::LoadPolicy::Explicit).is_err());
        assert!(unsafe { ffier::set_library_handle(None) }.is_err());
    }
}

#[cfg(all(
    test,
    windows,
    feature = "ffier-dynlookup",
    not(feature = "ffier-strong")
))]
#[allow(dead_code)]
mod executable_client {
    include!(concat!(env!("OUT_DIR"), "/generated.rs"));

    #[test]
    fn default_source_does_not_search_loaded_dlls() {
        let _library =
            unsafe { libloading::os::windows::Library::new(env!("FIXTURE_LIBRARY")).unwrap() };
        assert!(!ffier::Symbol::WindowsHandlesInitLog.is_available());
        let error = ffier::require(&[ffier::Symbol::WindowsHandlesInitLog]).unwrap_err();
        assert!(std::error::Error::source(&error).is_some());
    }
}
