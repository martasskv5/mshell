//! Talks to niri over its socket.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use niri_ipc::{Action, Output, Request, Response, Window, socket::Socket};

pub struct Niri(Socket);

impl Niri {
    pub fn connect() -> Result<Self> {
        Ok(Self(Socket::connect().context("cannot reach niri")?))
    }

    fn ask(&mut self, request: Request) -> Result<Response> {
        let reply = self.0.send(request).context("cannot talk to niri")?;
        reply.map_err(|error| anyhow::anyhow!("niri refused: {error}"))
    }

    pub fn focused_window(&mut self) -> Result<Option<Window>> {
        match self.ask(Request::FocusedWindow)? {
            Response::FocusedWindow(window) => Ok(window),
            other => bail!("unexpected reply {other:?}"),
        }
    }

    pub fn focused_output(&mut self) -> Result<Option<Output>> {
        match self.ask(Request::FocusedOutput)? {
            Response::FocusedOutput(output) => Ok(output),
            other => bail!("unexpected reply {other:?}"),
        }
    }

    /// By name.
    pub fn outputs(&mut self) -> Result<HashMap<String, Output>> {
        match self.ask(Request::Outputs)? {
            Response::Outputs(outputs) => Ok(outputs),
            other => bail!("unexpected reply {other:?}"),
        }
    }

    pub fn act(&mut self, action: Action) -> Result<()> {
        self.ask(Request::Action(action)).map(drop)
    }
}
