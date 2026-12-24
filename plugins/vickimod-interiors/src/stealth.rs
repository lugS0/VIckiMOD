//! Graduated stealth & witness/alarm-driven police escalation (no psychic cops).

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StealthState {
    Clear,
    UndetectedStealth,
    CivilianGraceWarning { caller_id: u32, remaining_sec: f32 },
    Interruptible911Call { caller_id: u32, remaining_sec: f32 },
    ArmedGuardCombat,
    CommercialAlarmCountdown { remaining_sec: f32 },
    PoliceDispatched,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StealthEvent {
    QuietLockpickEntry,
    LoudForceEntry { has_commercial_alarm: bool },
    UnlockedBalconyEntry,
    SpottedByCivilian { npc_id: u32 },
    WitnessedCrime { npc_id: u32 },
    SpottedByArmedGuard,
    PlayerExitedZone,
    CallerSubduedOrIntimidated { npc_id: u32 },
    CommercialAlarmTripped,
    Tick(f32),
}

#[derive(Debug, Clone, Copy)]
pub struct StealthMachine {
    pub state: StealthState,
    pub grace_window_sec: f32,
    pub call_911_sec: f32,
    pub alarm_dispatch_sec: f32,
}

impl Default for StealthMachine {
    fn default() -> Self {
        Self {
            state: StealthState::Clear,
            grace_window_sec: 6.0,
            call_911_sec: 5.0,
            alarm_dispatch_sec: 12.0,
        }
    }
}

impl StealthMachine {
    pub fn on_event(&mut self, event: StealthEvent) -> StealthState {
        match event {
            StealthEvent::QuietLockpickEntry | StealthEvent::UnlockedBalconyEntry => {
                if self.state == StealthState::Clear {
                    self.state = StealthState::UndetectedStealth;
                }
            }
            StealthEvent::LoudForceEntry {
                has_commercial_alarm,
            } => {
                if has_commercial_alarm {
                    self.state = StealthState::CommercialAlarmCountdown {
                        remaining_sec: self.alarm_dispatch_sec,
                    };
                } else if self.state == StealthState::Clear {
                    self.state = StealthState::UndetectedStealth;
                }
            }
            StealthEvent::SpottedByCivilian { npc_id } => match self.state {
                StealthState::Clear | StealthState::UndetectedStealth => {
                    self.state = StealthState::CivilianGraceWarning {
                        caller_id: npc_id,
                        remaining_sec: self.grace_window_sec,
                    };
                }
                StealthState::CivilianGraceWarning { .. } => {
                    self.state = StealthState::Interruptible911Call {
                        caller_id: npc_id,
                        remaining_sec: self.call_911_sec,
                    };
                }
                _ => {}
            },
            StealthEvent::WitnessedCrime { npc_id } => {
                if matches!(
                    self.state,
                    StealthState::Clear
                        | StealthState::UndetectedStealth
                        | StealthState::CivilianGraceWarning { .. }
                ) {
                    self.state = StealthState::Interruptible911Call {
                        caller_id: npc_id,
                        remaining_sec: self.call_911_sec,
                    };
                }
            }
            StealthEvent::SpottedByArmedGuard => {
                if self.state != StealthState::PoliceDispatched {
                    self.state = StealthState::ArmedGuardCombat;
                }
            }
            StealthEvent::CommercialAlarmTripped => {
                if self.state != StealthState::PoliceDispatched {
                    self.state = StealthState::CommercialAlarmCountdown {
                        remaining_sec: self.alarm_dispatch_sec,
                    };
                }
            }
            StealthEvent::CallerSubduedOrIntimidated { npc_id } => {
                if let StealthState::Interruptible911Call { caller_id, .. } = self.state
                    && caller_id == npc_id
                {
                    self.state = StealthState::UndetectedStealth;
                }
            }
            StealthEvent::PlayerExitedZone => match self.state {
                StealthState::UndetectedStealth
                | StealthState::CivilianGraceWarning { .. }
                | StealthState::PoliceDispatched
                | StealthState::ArmedGuardCombat => {
                    self.state = StealthState::Clear;
                }
                StealthState::Interruptible911Call { .. }
                | StealthState::CommercialAlarmCountdown { .. }
                | StealthState::Clear => {}
            },
            StealthEvent::Tick(dt) => {
                let dt = dt.max(0.0);
                match self.state {
                    StealthState::CivilianGraceWarning {
                        caller_id,
                        remaining_sec,
                    } => {
                        let next = remaining_sec - dt;
                        if next <= 0.0 {
                            self.state = StealthState::Interruptible911Call {
                                caller_id,
                                remaining_sec: self.call_911_sec,
                            };
                        } else {
                            self.state = StealthState::CivilianGraceWarning {
                                caller_id,
                                remaining_sec: next,
                            };
                        }
                    }
                    StealthState::Interruptible911Call {
                        caller_id,
                        remaining_sec,
                    } => {
                        let next = remaining_sec - dt;
                        if next <= 0.0 {
                            self.state = StealthState::PoliceDispatched;
                        } else {
                            self.state = StealthState::Interruptible911Call {
                                caller_id,
                                remaining_sec: next,
                            };
                        }
                    }
                    StealthState::CommercialAlarmCountdown { remaining_sec } => {
                        let next = remaining_sec - dt;
                        if next <= 0.0 {
                            self.state = StealthState::PoliceDispatched;
                        } else {
                            self.state = StealthState::CommercialAlarmCountdown {
                                remaining_sec: next,
                            };
                        }
                    }
                    _ => {}
                }
            }
        }
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_entry_and_interruptible_911_flow() {
        let mut sm = StealthMachine::default();
        assert_eq!(
            sm.on_event(StealthEvent::QuietLockpickEntry),
            StealthState::UndetectedStealth
        );
        assert!(matches!(
            sm.on_event(StealthEvent::SpottedByCivilian { npc_id: 7 }),
            StealthState::CivilianGraceWarning { .. }
        ));
        // Player leaves during grace window -> cleanly clears.
        assert_eq!(
            sm.on_event(StealthEvent::PlayerExitedZone),
            StealthState::Clear
        );

        // Re-enter and stay too long -> 911 call starts, then gets interrupted.
        sm.on_event(StealthEvent::UnlockedBalconyEntry);
        sm.on_event(StealthEvent::SpottedByCivilian { npc_id: 7 });
        sm.on_event(StealthEvent::SpottedByCivilian { npc_id: 7 });
        assert_eq!(
            sm.state,
            StealthState::Interruptible911Call {
                caller_id: 7,
                remaining_sec: 5.0
            }
        );
        sm.on_event(StealthEvent::Tick(2.0));
        assert_eq!(
            sm.on_event(StealthEvent::CallerSubduedOrIntimidated { npc_id: 7 }),
            StealthState::UndetectedStealth
        );
    }

    #[test]
    fn commercial_alarm_dispatches_after_delay() {
        let mut sm = StealthMachine::default();
        sm.on_event(StealthEvent::LoudForceEntry {
            has_commercial_alarm: true,
        });
        assert!(matches!(
            sm.state,
            StealthState::CommercialAlarmCountdown { .. }
        ));
        sm.on_event(StealthEvent::Tick(12.5));
        assert_eq!(sm.state, StealthState::PoliceDispatched);
    }
}
