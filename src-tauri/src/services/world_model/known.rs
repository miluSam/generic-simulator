//! 玩家已知（设计 4.6）：由事件按顺序推出，不另存。叙述、续章开场与核验的「已知事实」只用这里，
//! 未揭示的材料与看不到的状态根本不进上下文。
//!
//! - 到过的地点；在场时看得到的状态（VISIBLE）与那里摆着的物品，离开后记着最后看到的样子；
//! - 看过才知道的状态（ON_LOOK）在看过之后；只能经材料得知的（HIDDEN）只有自己改过才知道；
//! - 自己的动作造成的变化都知道；取得的材料、听到的陈述（仍是「某人说」）。
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::engine::slot_map_serde;
use super::{EntityKind, Event, Place, Visibility, WorldDef, WorldState};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Known {
    pub visited: BTreeSet<String>,
    #[serde(with = "slot_map_serde")]
    pub slots: BTreeMap<(String, String), String>,
    pub items: BTreeMap<String, Place>,
    pub revealed: BTreeSet<String>,
    pub heard: BTreeSet<String>,
    /// 玩家已可见的自定义扩展表 key 集合（HIDDEN 表未揭示前绝不暴露）
    pub visible_sheets: BTreeSet<String>,
}

pub(crate) fn initial_known(world: &WorldDef, initial_state: &WorldState) -> Known {
    let mut known = Known::default();
    look_around(world, initial_state, &mut known);
    known
}

/// 单步推进玩家已知层（供 `known_facts` 全量重放与 `checkpoint` 增量尾部重放共用）。
pub(crate) fn step_known(world: &WorldDef, state_after: &WorldState, known: &mut Known, event: &Event) {
    match event {
        Event::Arrived { .. } => {}
        Event::SlotChanged { entity, slot, to, .. } | Event::SlotObserved { entity, slot, value: to } => {
            known.slots.insert((entity.clone(), slot.clone()), to.clone());
        }
        Event::ContentsSeen { container, items } => {
            let place = match world.entity(container).map(|entity| entity.kind) {
                Some(EntityKind::Fixture) => Place::In(container.clone()),
                _ => Place::At(container.clone()),
            };
            // 看过之后没看到的物品，不再记在这里
            known.items.retain(|_, known_place| known_place != &place);
            for item in items {
                known.items.insert(item.clone(), place.clone());
            }
        }
        Event::ItemMoved { item, to, .. } => {
            known.items.insert(item.clone(), to.clone());
        }
        Event::MaterialRevealed { material } => {
            known.revealed.insert(material.clone());
        }
        Event::StatementHeard { statement, .. } => {
            known.heard.insert(statement.clone());
        }
        Event::SheetRowUpserted { sheet, .. } => {
            if world
                .modules
                .as_ref()
                .and_then(|m| m.sheet_def(sheet))
                .is_some_and(|def| def.visibility != Visibility::Hidden)
            {
                known.visible_sheets.insert(sheet.clone());
            }
        }
        Event::ResourceChanged { .. } | Event::Unlocked { .. } | Event::ActionPerformed { .. }
        | Event::NpcMoodChanged { .. } | Event::StatementsWithheld { .. } | Event::NpcRemembered { .. }
        | Event::AttributeChanged { .. } | Event::ProgressionChanged { .. } | Event::AbilityChanged { .. }
        | Event::StatusTagAdded { .. } | Event::StatusTagTicked { .. } | Event::StatusTagExpired { .. }
        | Event::SheetRowDeleted { .. } | Event::FieldLocked { .. } | Event::FieldUnlocked { .. }
        | Event::DiceChecked { .. } | Event::FreeActionSettled { .. } => {}
    }
    // 每个事件之后都看一眼眼前：在场看得到的东西随时都知道
    look_around(world, state_after, known);
}

pub(crate) fn known_facts(world: &WorldDef, events: &[Event]) -> Known {
    let mut state = WorldState::initial(world);
    let mut known = initial_known(world, &state);
    for event in events {
        state.apply(event);
        step_known(world, &state, &mut known, event);
    }
    known
}

fn look_around(world: &WorldDef, state: &WorldState, known: &mut Known) {
    known.visited.insert(state.location.clone());
    for entity in &world.entities {
        if state.location_of(world, &entity.key).as_deref() != Some(state.location.as_str()) {
            continue;
        }
        for (slot, def) in &entity.slots {
            if def.visibility == Visibility::Visible {
                if let Some(value) = state.slot(&entity.key, slot) {
                    known.slots.insert((entity.key.clone(), slot.clone()), value.to_string());
                }
            }
        }
    }
    for (item, place) in &state.items {
        let visible = match place {
            Place::HeldBy(actor) => actor == &world.player,
            Place::At(location) => location == &state.location,
            Place::In(_) | Place::Gone => false,
        };
        if visible {
            known.items.insert(item.clone(), place.clone());
        }
    }
    if let Some(sheets) = world.modules.as_ref().and_then(|m| m.sheets.as_ref()) {
        for def in &sheets.defs {
            if def.visibility == Visibility::Visible {
                known.visible_sheets.insert(def.key.clone());
            }
        }
    }
}
