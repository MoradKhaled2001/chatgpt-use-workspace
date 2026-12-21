use super::state::*;
use crate::tools::workspace_io::{self as io, Result};

impl Operation {
    pub fn message(
        &mut self,
        from: &str,
        to: &str,
        task_id: Option<String>,
        kind: &str,
        content: &str,
    ) -> Result<String> {
        if !self.agents.contains_key(from) || !self.agents.contains_key(to) {
            return Err("unknown message sender/recipient".into());
        }
        if task_id
            .as_ref()
            .is_some_and(|id| !self.tasks.contains_key(id))
        {
            return Err("unknown message task".into());
        }
        if content.len() > 8192 {
            return Err("message limit is 8192 bytes".into());
        }
        if ![
            "info",
            "question",
            "answer",
            "blocked",
            "progress",
            "result",
            "review_request",
            "instruction",
            "warning",
        ]
        .contains(&kind)
        {
            return Err("unknown message type".into());
        }
        if self.messages.len() >= 500 {
            let i = self
                .messages
                .iter()
                .position(|m| m.read)
                .ok_or("inbox full: consume messages before sending more")?;
            self.messages.remove(i);
        }
        let id = io::id();
        self.messages.push(Message {
            message_id: id.clone(),
            from: from.into(),
            to: to.into(),
            task_id,
            timestamp: io::timestamp(),
            kind: kind.into(),
            content: content.into(),
            read: false,
        });
        Ok(id)
    }
    pub fn inbox(&mut self, agent: &str, mark_read: bool) -> Vec<Message> {
        self.messages
            .iter_mut()
            .filter(|m| m.to == agent && !m.read)
            .take(50)
            .map(|m| {
                let out = m.clone();
                if mark_read {
                    m.read = true;
                }
                out
            })
            .collect()
    }
}
