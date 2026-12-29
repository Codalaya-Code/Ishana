//! The engine: the only owner of the database.
//!
//! It has a thread of its own. As a task among the connections, it would keep
//! them from sending its answers while it works through a long queue.

use ishana_core::{Database, Edit, Path, WriteError};
use ishana_protocol::{Error, ErrorCode, Reply, Success};
use tokio::sync::mpsc;

use crate::connection::{Client, Data, Slot};

/// How many requests can wait for the engine. When the queue is full,
/// connections stop reading, which slows their clients down.
pub(crate) const QUEUE: usize = 1024;

/// One valid request, and where its answer goes.
pub(crate) struct Job {
    pub id: u64,
    pub command: Command,
    pub client: Client,
    pub slot: Slot,
}

pub(crate) enum Command {
    Get(Path),
    Write(Edit),
    #[cfg(test)]
    Fail,
}

/// Runs requests one at a time, until nothing can send any more.
pub(crate) fn run(mut jobs: mpsc::Receiver<Job>) {
    let mut database = Database::new();
    while let Some(job) = jobs.blocking_recv() {
        let reply = match answer(&mut database, job.command) {
            Ok(success) => Reply::success(job.id, success),
            Err(error) => Reply::error(job.id, error),
        };
        job.client.reply(reply, job.slot);
    }
}

fn answer(database: &mut Database, command: Command) -> Result<Success<Data>, Error> {
    match command {
        // This copies nothing. The value is turned into JSON by the connection.
        Command::Get(path) => Ok(Success::Read {
            rev: database.revision(),
            value: database.get(&path).cloned(),
        }),
        Command::Write(edit) => match database.apply(edit) {
            Ok(write) => Ok(Success::Written {
                rev: write.revision,
            }),
            Err(error) => Err(write_error(&error)),
        },
        #[cfg(test)]
        Command::Fail => panic!("this failure is part of a test"),
    }
}

fn write_error(error: &WriteError) -> Error {
    let code = match error {
        WriteError::Value(_) => ErrorCode::InvalidValue,
        WriteError::Array(_) => ErrorCode::InsideArray,
    };
    Error::new(code, error.to_string())
}
