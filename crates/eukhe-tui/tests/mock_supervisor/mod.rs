use super::supervisor_wire::{hello, write_json};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

pub(super) struct MockSupervisor(UnixListener);

impl MockSupervisor {
    pub(super) fn bind(socket: &Path) -> Self {
        Self(UnixListener::bind(socket).expect("bind mock socket"))
    }

    pub(super) fn accept(&self, capabilities: &[&str]) -> (UnixStream, UnixStream) {
        let (reader, _) = self.0.accept().expect("accept");
        let mut writer = reader.try_clone().expect("clone mock socket");
        write_json(&mut writer, &hello(serde_json::json!(capabilities)));
        (reader, writer)
    }
}
