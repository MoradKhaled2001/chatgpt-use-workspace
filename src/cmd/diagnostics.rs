use crate::cli::{PermissionMode, WorkspaceInfoArgs};
use crate::protocol::ToolCall;
use anyhow::{anyhow, Result};
use serde_json::json;
use std::path::PathBuf;

pub fn run(name: &str, args: &WorkspaceInfoArgs) -> Result<()> {
    let cwd = match &args.cwd {
        Some(p) => PathBuf::from(p),
        None => std::env::current_dir()?,
    };
    let call = ToolCall {
        id: format!("cli_{name}"),
        name: name.to_string(),
        input: json!({}),
    };
    let result = crate::tools::execute(&call, &cwd, true, PermissionMode::Trusted);
    if !result.ok {
        return Err(anyhow!(result.content));
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&result.content) {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        println!("{}", result.content);
    }
    Ok(())
}
