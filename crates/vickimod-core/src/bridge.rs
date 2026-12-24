//! Bounded command bus for diegetic world/UI intents (`SetDoorLock`, `ToggleEntitySet`,
//! `ShowLocationBanner`, and `QuietSmsAlert`) pushed by plugins to `CoreHost`.

use std::collections::VecDeque;

pub const MAX_PENDING_COMMANDS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineCommand {
    SetDoorLock {
        placement_id: u32,
        door_idx: u16,
        locked: bool,
    },
    ToggleEntitySet {
        placement_id: u32,
        set_hash: u32,
        enable: bool,
    },
    ShowLocationBanner {
        text: String,
    },
    QuietSmsAlert {
        sender: String,
        body: String,
    },
}

#[derive(Debug, Default)]
pub struct CommandBus {
    queue: VecDeque<EngineCommand>,
}

impl CommandBus {
    pub fn push(&mut self, cmd: EngineCommand) {
        if self.queue.len() >= MAX_PENDING_COMMANDS {
            self.queue.pop_front();
        }
        self.queue.push_back(cmd);
    }

    pub fn drain_all(&mut self) -> Vec<EngineCommand> {
        self.queue.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}
