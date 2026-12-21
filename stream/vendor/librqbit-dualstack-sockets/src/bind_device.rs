// Modified by Luma: support explicit Windows interface indices via WinSock.
#[cfg(test)]
pub(crate) mod tests;

use crate::Error;
use std::{ffi::CString, num::NonZeroU32, str::FromStr};

#[derive(Debug, Clone)]
pub struct BindDevice {
    #[allow(unused)]
    index: NonZeroU32,
    #[allow(unused)]
    name: CString,
}

impl BindDevice {
    #[cfg(not(windows))]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;

        let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        let index = NonZeroU32::new(index)
            .ok_or_else(|| Error::BindDeviceInvalidError(std::io::Error::last_os_error()))?;
        Ok(Self { index, name })
    }

    #[cfg(windows)]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        // Index 0 means system routing. Never silently accept it for a bound session.
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::BindDeviceInvalid);
        }
        let index = name
            .parse::<NonZeroU32>()
            .map_err(|_| Error::BindDeviceInvalid)?;
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;
        Ok(Self { index, name })
    }

    pub fn index(&self) -> NonZeroU32 {
        self.index
    }

    pub fn name(&self) -> &str {
        // We constructed from a string so this can't fail
        unsafe { std::str::from_utf8_unchecked(self.name.to_bytes()) }
    }

    #[cfg(target_os = "macos")]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        if is_v6 {
            sref.bind_device_by_index_v6(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        } else {
            sref.bind_device_by_index_v4(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        }
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    pub fn bind_sref(&self, sref: &socket2::Socket, _is_v6: bool) -> crate::Result<()> {
        let name = self.name.as_bytes_with_nul();
        sref.bind_device(Some(name))
            .map_err(Error::BindDeviceSetDeviceError)
    }

    #[cfg(windows)]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, SOCKET, SOCKET_ERROR,
            WSAGetLastError, setsockopt,
        };

        // IPv4 takes the interface index in network byte order, IPv6 in host order.
        let (level, option, index) = if is_v6 {
            (IPPROTO_IPV6, IPV6_UNICAST_IF, self.index.get())
        } else {
            (IPPROTO_IP, IP_UNICAST_IF, self.index.get().to_be())
        };
        // SAFETY: the socket and DWORD are borrowed for the synchronous call only.
        let rc = unsafe {
            setsockopt(
                sref.as_raw_socket() as SOCKET,
                level,
                option,
                std::ptr::from_ref(&index).cast(),
                std::mem::size_of_val(&index) as i32,
            )
        };
        if rc == SOCKET_ERROR {
            // SAFETY: read this thread's WinSock error before any other socket call.
            let err = unsafe { WSAGetLastError() };
            return Err(Error::BindDeviceSetDeviceError(
                std::io::Error::from_raw_os_error(err),
            ));
        }
        Ok(())
    }
}

#[cfg(all(windows, test))]
#[test]
fn windows_uses_explicit_nonzero_indices() {
    for value in ["", "0", "+1", "-1", "1 ", "Wi-Fi", "4294967296"] {
        assert!(BindDevice::new_from_name(value).is_err());
    }
    assert_eq!(BindDevice::new_from_name("23").unwrap().index().get(), 23);
}

impl FromStr for BindDevice {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new_from_name(s)
    }
}
