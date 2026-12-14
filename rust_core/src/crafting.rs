//! Pure crafting state, ported from crafting.py (SOLO survival only).
//! Delivery, inventory persistence and RPC dispatch must be supplied by the game runtime.
use crate::wire;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub name: String, pub amount: u32, pub durability: f32, pub ammo: i32, pub skin: i32 }
pub type Slots = BTreeMap<u8, Item>;
pub type Costs = BTreeMap<String, u32>;
#[derive(Clone, Debug)]
pub struct Recipe { pub craftable: bool, pub blueprint: bool, pub duration: f64, pub requirements: Costs }
#[derive(Clone, Debug, PartialEq)]
pub struct Job { pub name: String, pub amount: u32, pub skin: i32, pub duration: u32, pub remaining: u32, pub deadline: Option<f64>, costs_per_unit: Costs, base_duration: f64, interval: f64, applied_rate: Option<f64> }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error { Invalid, Insufficient, Unknown, Overflow, Delivery }
pub type Result<T> = std::result::Result<T, Error>;

pub fn valid_rate(rate: f64) -> bool { rate.is_finite() && (0.25..=10_000.).contains(&rate) }
fn multiplied(costs: &Costs, amount: u32) -> Result<Costs> {
    costs.iter().map(|(n,a)| Ok((n.clone(),a.checked_mul(amount).ok_or(Error::Overflow)?))).collect()
}
/// Check all ingredients before mutation. Preserve slots >= 30 and consume lowest slots first.
pub fn consume(slots: &mut Slots, costs: &Costs) -> Result<Vec<u8>> {
    for (name, &need) in costs {
        let have: u64 = slots.iter().filter(|(&i, item)| i < 30 && item.name == *name).map(|(_,item)| u64::from(item.amount)).sum();
        if have < u64::from(need) { return Err(Error::Insufficient); }
    }
    let mut changed = BTreeSet::new();
    for (name, &need) in costs {
        let mut left = need;
        for (&i,item) in slots.iter_mut() {
            if left == 0 { break; }
            if i >= 30 || item.name != *name { continue; }
            let taken = left.min(item.amount);
            if taken == 0 { continue; }
            item.amount -= taken; left -= taken; changed.insert(i);
        }
    }
    for &i in &changed { if slots.get(&i).map_or(false, |x| x.amount == 0) { slots.remove(&i); } }
    Ok(changed.into_iter().collect())
}
impl Job {
    pub fn wire(&self) -> wire::Result<Vec<u8>> {
        let mut b = wire::string(Some(&self.name))?;
        b.extend(wire::varint(i64::from(self.amount))); b.extend(wire::varint(i64::from(self.skin))); b.extend(wire::varint(i64::from(self.remaining))); Ok(b)
    }
}
#[derive(Clone, Debug, Default)]
pub struct Queue { jobs: VecDeque<Job> }
impl Queue {
    pub fn jobs(&self) -> &VecDeque<Job> { &self.jobs }
    pub fn initial(&self) -> wire::Result<Vec<u8>> {
        let mut b = (self.jobs.len() as u32).to_le_bytes().to_vec();
        for j in &self.jobs { b.extend(j.wire()?); }
        b.extend([0;8]); Ok(b)
    }
    pub fn enqueue(&mut self, slots: &mut Slots, learned: &BTreeSet<String>, name: &str, recipe: &Recipe, amount: u32, skin: i32, rate: f64, now: f64) -> Result<Vec<u8>> {
        if !recipe.craftable || recipe.blueprint && !learned.contains(name) { return Err(Error::Unknown); }
        if self.jobs.len() >= 5 || !(1..=1000).contains(&amount) || !(-1..1_000_000).contains(&skin) || !valid_rate(rate) || !now.is_finite() || now < 0. || !recipe.duration.is_finite() || recipe.duration < 0. || recipe.requirements.is_empty() || recipe.requirements.values().any(|&n| n == 0) || name.len() > 65534 { return Err(Error::Invalid); }
        let interval = (recipe.duration / rate / 10.0 /*CRAFT10X*/).max(0.001);
        let duration = interval.ceil().max(1.);
        if duration > u32::MAX as f64 { return Err(Error::Overflow); }
        let costs = multiplied(&recipe.requirements, amount)?;
        let changed = consume(slots, &costs)?;
        let first = self.jobs.is_empty();
        self.jobs.push_back(Job {name:name.to_owned(), amount, skin:if skin==0 {-1} else {skin}, duration:duration as u32, remaining:duration as u32, deadline:if first{Some(now+interval)}else{None},costs_per_unit:recipe.requirements.clone(),base_duration:recipe.duration,interval,applied_rate:Some(rate)});
        Ok(changed)
    }
    /// Caller must deliver the complete refund atomically (inventory or world drop), or return an error without mutation.
    pub fn cancel(&mut self, index: usize, now: f64, refund: impl FnOnce(&Costs) -> Result<()>) -> Result<()> {
        if !now.is_finite() || now < 0. { return Err(Error::Invalid); }
        let j = self.jobs.get(index).ok_or(Error::Invalid)?;
        refund(&multiplied(&j.costs_per_unit,j.amount)?)?;
        self.jobs.remove(index);
        if index==0 { if let Some(j)=self.jobs.front_mut(){j.deadline=Some(now+j.interval);} }
        Ok(())
    }
    /// Delivery callback must be atomic. Failed delivery keeps the whole job and retries in 2s.
    pub fn tick(&mut self, now: f64, rate: f64, deliver: impl FnOnce(&str,u32,i32) -> Result<()>) -> Result<Option<u32>> {
        if !valid_rate(rate) || !now.is_finite() || now < 0. { return Err(Error::Invalid); }
        // The rate applies to time, not to an additional output multiplier.
        for j in &mut self.jobs {
            if j.applied_rate != Some(rate) {
                let interval=(j.base_duration / rate / 10.0).max(0.001);
                if let (Some(_),Some(deadline))=(j.applied_rate,j.deadline) {
                    j.deadline=Some(now+(deadline-now).max(0.)/j.interval*interval);
                }
                j.interval=interval; j.duration=interval.ceil().max(1.) as u32;
                if j.deadline.is_none(){j.remaining=j.duration;}
                j.applied_rate=Some(rate);
            }
        }
        let Some(j)=self.jobs.front_mut() else {return Ok(None)};
        let deadline=*j.deadline.get_or_insert(now+j.interval);
        j.remaining=(deadline-now).ceil().max(0.) as u32;
        if now+1e-9 < deadline { return Ok(None); }
        let count=j.amount.min((((now-deadline).max(0.)/j.interval+1e-9).floor() as u32).saturating_add(1));
        if deliver(&j.name,count,j.skin).is_err() { j.deadline=Some(now+2.);j.remaining=2;return Err(Error::Delivery); }
        j.amount-=count;
        if j.amount==0 { self.jobs.pop_front(); if let Some(next)=self.jobs.front_mut(){next.deadline=Some(now+next.interval);} }
        else {let next=deadline+f64::from(count)*j.interval;j.deadline=Some(next);j.remaining=(next-now).ceil().max(1.) as u32;}
        Ok(Some(count))
    }
}

/// Restored jobs contain no persisted monotonic clock; rebase first deadline.
#[derive(Clone,Debug,PartialEq)]
pub struct SavedJob {pub name:String,pub amount:u32,pub skin:i32,pub duration:u32,pub remaining:u32}
impl Queue {
    pub fn saved(&self, now:f64)->Result<Vec<SavedJob>>{
        if !now.is_finite()||now<0.{return Err(Error::Invalid);}
        Ok(self.jobs.iter().enumerate().map(|(i,j)|SavedJob{name:j.name.clone(),amount:j.amount,skin:j.skin,duration:j.duration,remaining:if i==0{(j.deadline.unwrap_or(now+f64::from(j.remaining))-now).ceil().max(1.) as u32}else{j.remaining}}).collect())
    }
    pub fn restore(saved:Vec<SavedJob>, now:f64, recipe:impl Fn(&str)->Option<Recipe>)->Result<Self>{
        if !now.is_finite()||now<0.||saved.len()>5{return Err(Error::Invalid);}
        let mut jobs=VecDeque::new();
        for (i,j) in saved.into_iter().enumerate(){
            if !(1..=1000).contains(&j.amount)||!(-1..1_000_000).contains(&j.skin)||j.duration==0||j.remaining==0{return Err(Error::Invalid);}
            let r=recipe(&j.name).ok_or(Error::Unknown)?;
            if !r.craftable||r.requirements.is_empty()||r.requirements.values().any(|&n|n==0){return Err(Error::Invalid);}
            jobs.push_back(Job{name:j.name,amount:j.amount,skin:j.skin,duration:j.duration,remaining:j.remaining,deadline:if i==0{Some(now+f64::from(j.remaining))}else{None},costs_per_unit:r.requirements,base_duration:r.duration,interval:f64::from(j.duration),applied_rate:None});
        }
        Ok(Self{jobs})
    }
}
