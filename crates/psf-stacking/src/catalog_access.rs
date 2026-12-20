//! Where long work reads and writes a catalog, one short step at a time.
//!
//! A pass that reads files or measures pixels between its queries takes a
//! [`CatalogAccess`] instead of a connection. The server gives its catalog,
//! which takes a reader or its one writer for each step, so other writes run
//! between steps. The CLI and tests give a [`Connection`] they opened.

use anyhow::Result;
use rusqlite::Connection;
use std::cell::RefCell;

/// Runs one step of database work at a time. Use [`CatalogSteps`] to call
/// it; these two methods keep the trait usable as `&dyn CatalogAccess`.
pub trait CatalogAccess {
    /// Run `step`, which only reads. It may run twice, after the catalog's
    /// file was found replaced.
    fn read_dyn(&self, step: &mut dyn FnMut(&Connection) -> Result<()>) -> Result<()>;
    /// Run `step`, which may write, once.
    fn write_dyn(&self, step: &mut dyn FnMut(&Connection) -> Result<()>) -> Result<()>;
    /// Whether the catalog cannot be written, as on read-only storage. Ask
    /// this, not the connection a read step gets: a reader is read-only.
    fn is_read_only(&self) -> bool;
}

/// The steps themselves, with their results, on any [`CatalogAccess`].
pub trait CatalogSteps: CatalogAccess {
    /// Run `step`, which only reads, and return what it read.
    fn read_step<T>(&self, step: impl Fn(&Connection) -> Result<T>) -> Result<T> {
        let mut read = None;
        self.read_dyn(&mut |conn| {
            read = Some(step(conn)?);
            Ok(())
        })?;
        Ok(read.expect("a read step that succeeded returned a value"))
    }

    /// Run `step`, which may write, and return what it returned.
    fn write_step<T>(&self, step: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut step = Some(step);
        let mut written = None;
        self.write_dyn(&mut |conn| {
            let step = step.take().expect("a write step runs once");
            written = Some(step(conn)?);
            Ok(())
        })?;
        Ok(written.expect("a write step that succeeded returned a value"))
    }
}

impl<A: CatalogAccess + ?Sized> CatalogSteps for A {}

impl CatalogAccess for Connection {
    fn read_dyn(&self, step: &mut dyn FnMut(&Connection) -> Result<()>) -> Result<()> {
        step(self)
    }
    fn write_dyn(&self, step: &mut dyn FnMut(&Connection) -> Result<()>) -> Result<()> {
        step(self)
    }
    fn is_read_only(&self) -> bool {
        self.is_readonly(rusqlite::MAIN_DB).unwrap_or(true)
    }
}

/// Lets a read step that needs `FnMut` run where the caller wants `Fn`.
pub fn shared_step<'a>(
    step: &'a mut dyn FnMut(&Connection) -> Result<()>,
) -> impl Fn(&Connection) -> Result<()> + 'a {
    let step = RefCell::new(step);
    move |conn| (step.borrow_mut())(conn)
}
