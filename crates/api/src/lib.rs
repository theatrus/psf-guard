//! What PSF Guard's server and its planner (`director`) share: the error an
//! API handler returns, the envelope every response comes in, who a request
//! comes from, and the TypeScript declarations generated from the response
//! types. A module that uses only these can be built without the server.

pub mod access;
pub mod declarations;
pub mod error;
pub mod response;
