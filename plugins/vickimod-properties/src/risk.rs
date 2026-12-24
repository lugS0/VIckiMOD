//! Systemic opsec & heat-driven risk engine (zero tax/utility nagging).
//! Covers legal-home search warrants (sparing `HiddenSafe`), over-laundering audits,
//! gang shakedowns, NPC burglaries, and compound/runner raids with quiet SMS alerts.

use crate::catalog::{PropertyCatalog, SecurityUpgrade};
use crate::fleet::FleetManager;
use crate::market::PropertyMarket;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskEvent {
    SearchWarrant {
        property_id: u32,
        seized_unhidden_cash: i64,
        spared_hidden_safe_cash: i64,
    },
    OverLaunderingAudit {
        freeze_seconds: u32,
    },
    OpportunisticBurglary {
        property_id: u32,
        auto_repelled: bool,
        lost_cash: i64,
    },
    TurfShakedown {
        property_id: u32,
    },
}

impl RiskEvent {
    pub fn to_quiet_sms(&self, catalog: &PropertyCatalog) -> (&'static str, String) {
        let name_of = |id: u32| {
            catalog
                .find(id)
                .map_or_else(|| format!("Site #{id}"), |p| p.name.clone())
        };
        match self {
            Self::SearchWarrant {
                property_id,
                seized_unhidden_cash,
                spared_hidden_safe_cash,
            } => (
                "Opsec Alert",
                format!(
                    "Warrant served at {}: ${} seized (${} safe in Hidden Safe).",
                    name_of(*property_id),
                    seized_unhidden_cash,
                    spared_hidden_safe_cash
                ),
            ),
            Self::OverLaunderingAudit { freeze_seconds } => (
                "BuckMe Compliance",
                format!("Suspicious cash velocity triggered a {freeze_seconds}s account review."),
            ),
            Self::OpportunisticBurglary {
                property_id,
                auto_repelled,
                lost_cash,
            } => {
                if *auto_repelled {
                    (
                        "Home Security",
                        format!(
                            "Intruder repelled at {} by upgraded security.",
                            name_of(*property_id)
                        ),
                    )
                } else {
                    (
                        "Home Security",
                        format!(
                            "Break-in at {} while away: ${} stolen from unguarded stash.",
                            name_of(*property_id),
                            lost_cash
                        ),
                    )
                }
            }
            Self::TurfShakedown { property_id } => (
                "Front Manager",
                format!("Rival crew demanding a cut at {}.", name_of(*property_id)),
            ),
        }
    }
}

pub fn evaluate_home_warrant(
    property_id: u32,
    market: &mut PropertyMarket,
    fleet: &FleetManager,
    catalog: &PropertyCatalog,
) -> Option<RiskEvent> {
    let heat_bleed = fleet.legal_home_heat_bleed(property_id, catalog);
    let st = market.owned.get_mut(&property_id)?;
    let total_exposure = heat_bleed + st.heat_level;
    if total_exposure < 3 && st.site_dirty_cash < 100_000 {
        return None;
    }

    let spared = if st.upgrades.contains(&SecurityUpgrade::HiddenSafe) {
        st.hidden_safe_cash
    } else {
        0
    };
    let seized = st.site_dirty_cash;
    st.site_dirty_cash = 0;
    st.contraband_units = 0;
    st.heat_level = 0;

    Some(RiskEvent::SearchWarrant {
        property_id,
        seized_unhidden_cash: seized,
        spared_hidden_safe_cash: spared,
    })
}

pub fn resolve_opportunistic_burglary(
    property_id: u32,
    market: &mut PropertyMarket,
) -> Option<RiskEvent> {
    let st = market.owned.get_mut(&property_id)?;
    if st.site_dirty_cash <= 0 {
        return None;
    }
    if st.guard_strength() >= 3 {
        return Some(RiskEvent::OpportunisticBurglary {
            property_id,
            auto_repelled: true,
            lost_cash: 0,
        });
    }
    let stolen = (st.site_dirty_cash / 4).min(25_000);
    st.site_dirty_cash -= stolen;
    Some(RiskEvent::OpportunisticBurglary {
        property_id,
        auto_repelled: false,
        lost_cash: stolen,
    })
}
