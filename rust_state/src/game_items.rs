use crate::{gameplay::Player, inventory::Catalog};
use std::io;

pub const SHOT_WEAR: f32 = 0.5;

fn invalid() -> io::Error {
    io::Error::other("invalid selected game item")
}

pub fn reload(player: &mut Player, catalog: &Catalog, claimed: i64, dev: bool) -> io::Result<bool> {
    let slot = 24 + u8::try_from(player.selected).map_err(|_| invalid())?;
    if slot >= 30 {
        return Err(invalid());
    }
    let held = player.slots.get(&slot).ok_or_else(invalid)?;
    let weapon = catalog.items.get(&held.name).ok_or_else(invalid)?;
    if i64::from(weapon.id) != claimed {
        return Err(invalid());
    }
    let (capacity, resource) = match held.name.as_str() {
        "wooden.bow" => (1, "arrow"),
        "assault.rifle" => (30, "556.bullet"),
        "revolver" => (7, "44.bullet"),
        "shotgun" => (2, "shell"),
        "hunting.rifle" => (2, "556.bullet"),
        "rocket.launcher" => (1, "rocket"),
        _ => return Err(invalid()),
    };
    let ammunition = catalog.items.get(resource).ok_or_else(invalid)?;
    if !dev && ammunition.blueprint && !player.learned.contains(resource) {
        return Ok(false);
    }

    let loaded = held.ammo.clamp(0, capacity);
    let mut needed = (capacity - loaded) as u32;
    let mut taken = 0;
    for index in 0..30 {
        if needed == 0 {
            break;
        }
        if let Some(stack) = player.slots.get_mut(&index).filter(|item| item.name == resource) {
            let amount = needed.min(stack.amount);
            needed -= amount;
            taken += amount;
            stack.amount -= amount;
            if stack.amount == 0 {
                player.slots.remove(&index);
            }
        }
    }
    if taken > 0 {
        player.slots.get_mut(&slot).unwrap().ammo = loaded + taken as i32;
    }
    Ok(taken > 0)
}
