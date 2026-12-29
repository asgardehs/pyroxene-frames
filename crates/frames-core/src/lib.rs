//! The engine of Pyroxene Frames: opens documentation projects in DITA, DocBook, MkDocs and plain Markdown, checks
//! them, changes them and publishes them.
//!
//! Two rules shape everything here:
//!
//! - **The files are the project.** A project is read from its own files, in the format it's in, and nothing about it
//!   is kept anywhere else.
//! - **An edit changes only what it's about.** Files are never written out again from what was read. Every reader keeps
//!   the place of what it finds, and an edit replaces those bytes ([`files::Edit`]).

pub mod completion;
pub mod doc;
pub mod editor;
pub mod files;
pub mod formats;
pub mod paths;
pub mod project;
pub mod reference;
pub mod relaxng;
pub mod relocate;
pub mod site;
pub mod xml;
pub mod yaml;
