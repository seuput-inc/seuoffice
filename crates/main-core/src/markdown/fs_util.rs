//! The few Node `fs` calls the markdown modules share, backed by [`crate::node_fs`].

use std::fs;

use crate::node_fs::{self, NodeError, namespaced, node_error};

pub fn plain_error(message: &str) -> NodeError {
    NodeError::plain(message)
}

pub fn read_file_bytes(path: &str) -> Result<Vec<u8>, NodeError> {
    node_fs::read_file(path)
}

pub fn read_file_utf8(path: &str) -> Result<String, NodeError> {
    read_file_bytes(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

pub fn sha256_file(path: &str) -> Result<String, NodeError> {
    node_fs::sha256_file(path)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::common::sha256_hex_bytes(bytes)
}

pub fn mkdir_p(path: &str) -> Result<(), NodeError> {
    node_fs::mkdir_recursive(path)
}

pub fn mkdir(path: &str) -> Result<(), NodeError> {
    fs::create_dir(namespaced(path)).map_err(|e| node_error(&e, "mkdir", path))
}

pub fn write_file_excl(path: &str, bytes: &[u8]) -> Result<(), NodeError> {
    node_fs::write_file_new(path, bytes)
}

pub fn copy_file_excl(source: &str, target: &str) -> Result<(), NodeError> {
    node_fs::copy_file(source, target, true)
}

pub fn rm_recursive_force(path: &str) -> Result<(), NodeError> {
    node_fs::rm_recursive_force(path)
}

pub fn rm_file(path: &str, force: bool) -> Result<(), NodeError> {
    node_fs::rm_file(path, force)
}

pub fn rename(from: &str, to: &str) -> Result<(), NodeError> {
    node_fs::rename(from, to)
}

pub fn is_path_inside(root: &str, candidate: &str) -> bool {
    use jscompat::node_path::host::{SEP, is_absolute, relative};
    let from_root = relative(root, candidate);
    !from_root.is_empty()
        && from_root != ".."
        && !from_root.starts_with(&format!("..{SEP}"))
        && !is_absolute(&from_root)
}
