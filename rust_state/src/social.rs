//! SOLO history/presence rules, using separate keys for the isolated recovery server.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use crate::playfab::VerifiedAccount;
#[derive(Default)]
pub struct History { pending: VecDeque<VerifiedAccount>, recent: BTreeMap<String,f64>, inflight: Option<String>, retries: BTreeMap<String,u8>, retry_after: f64 }
impl History {
    pub fn enqueue(&mut self, account: &VerifiedAccount, now: f64) -> bool {
        let id=account.id();
        if !now.is_finite() || self.pending.len()+usize::from(self.inflight.is_some())>=512 || self.inflight.as_deref()==Some(id) || self.pending.iter().any(|a| a.id()==id) || self.recent.get(id).is_some_and(|t|now-*t<60.) {return false;}
        self.pending.push_back(account.clone()); true
    }
    pub fn pop(&mut self)->Option<VerifiedAccount>{self.pop_at(f64::MAX)}
    pub fn pop_at(&mut self,now:f64)->Option<VerifiedAccount>{if self.inflight.is_some()||now<self.retry_after{return None;}let a=self.pending.pop_front()?;self.inflight=Some(a.id().into());Some(a)}
    pub fn failed(&mut self){if let Some(id)=self.inflight.take(){self.retries.remove(&id);}}
    pub fn retry(&mut self,account:&VerifiedAccount,now:f64){let id=account.id();if self.inflight.as_deref()!=Some(id){return;}self.inflight=None;let count=self.retries.entry(id.into()).or_default();if *count>=3||!now.is_finite(){self.retries.remove(id);return;}*count+=1;self.pending.push_back(account.clone());self.retry_after=now+5.;}
    pub fn mark(&mut self, account:&VerifiedAccount, now:f64){self.inflight=None;self.retries.remove(account.id());self.recent.insert(account.id().into(),now);if self.recent.len()>4096 {if let Some(k)=self.recent.iter().min_by(|a,b|a.1.total_cmp(b.1)).map(|(k,_)|k.clone()){self.recent.remove(&k);}}}
}
pub fn presence<'a>(accounts:impl IntoIterator<Item=&'a str>)->Vec<String>{accounts.into_iter().filter(|s|!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-')).collect::<BTreeSet<_>>().into_iter().take(512).map(str::to_owned).collect()}
#[cfg(test)]mod tests{use super::*;#[test]fn private_presence(){assert_eq!(presence(["B","A","B","invalid!",""]),vec!["A","B"]);let many:Vec<_>=(0..600).map(|i|format!("A{i:03}")).collect();assert_eq!(presence(many.iter().map(String::as_str)).len(),512);}}
