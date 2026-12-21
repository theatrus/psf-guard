//! Remote workers: the protocol a worker and its server speak, the board
//! that places tasks on workers, the tools a worker runs (RC-Astro and
//! Seiza's models), their installs, and the command-line commands that
//! manage them. It knows nothing of the server's routes or state.

pub mod commands;
pub mod remote_work;
pub mod seiza_install;
pub mod workers;
