//! Finds a running copy of the program through a local socket.

use std::{
    env,
    future::{self, Ready},
    io,
};

use interprocess::local_socket::{
    GenericFilePath, ListenerOptions, Name,
    tokio::{Listener, Stream, prelude::*},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc::UnboundedSender,
};

use crate::Action;

/// Asks the running copy to open its window.
const OPEN: u8 = b'o';

/// The program's place in the user's desktop session.
pub struct Session;

impl Session {
    /// Joins the session, or returns `None` if another copy is running.
    pub async fn join(actions: UnboundedSender<Action>) -> io::Result<Option<Self>> {
        if Stream::connect(socket_name()?).await.is_ok() {
            return Ok(None);
        }
        let listener = ListenerOptions::new()
            .name(socket_name()?)
            // A copy that crashed on macOS leaves its socket behind.
            .try_overwrite(true)
            .create_tokio()?;
        tokio::spawn(listen(listener, actions));
        Ok(Some(Self))
    }

    /// Asks the running copy to open its window.
    pub async fn open_running() -> io::Result<()> {
        let mut stream = Stream::connect(socket_name()?).await?;
        stream.write_all(&[OPEN]).await?;
        stream.flush().await
    }

    /// Whether the desktop shows tray icons.
    #[expect(clippy::unused_self, reason = "only Linux has to ask")]
    pub fn has_tray(&self) -> Ready<bool> {
        future::ready(true)
    }
}

/// Names a socket that belongs to this user.
fn socket_name() -> io::Result<Name<'static>> {
    let path = if cfg!(windows) {
        let user = env::var("USERNAME").unwrap_or_default();
        format!(r"\\.\pipe\horiometer-{user}").into()
    } else {
        env::temp_dir().join("horiometer.sock")
    };
    path.to_fs_name::<GenericFilePath>()
}

async fn listen(listener: Listener, actions: UnboundedSender<Action>) {
    while let Ok(mut stream) = listener.accept().await {
        // A copy that only checks for this one sends nothing.
        if stream.read_u8().await.is_ok_and(|byte| byte == OPEN)
            && actions.send(Action::Open).is_err()
        {
            return;
        }
    }
}
