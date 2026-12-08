//! Strict game-server validation. No client-side trust or automatic permanent bans.
#[derive(Debug, Clone, Copy)]
pub struct MotionBudget { at: f64, credit: f64 }
impl MotionBudget {
    pub fn new(now: f64) -> Self { Self { at: now, credit: 3.0 } }
    pub fn admit(&mut self, now: f64, distance: f64) -> bool {
        if !now.is_finite() || !distance.is_finite() || distance < 0.0 || now < self.at { return false; }
        self.credit = (self.credit + (now-self.at)*9.0).min(3.0);
        self.at = now;
        if distance > self.credit + 1e-6 { return false; }
        self.credit = (self.credit-distance).max(0.0); true
    }
}
// Position is the accepted player root. Approximate vertical hit region, not an exact Unity capsule.
fn sub(a:[f64;3],b:[f64;3])->[f64;3]{std::array::from_fn(|i|a[i]-b[i])}
fn dot(a:[f64;3],b:[f64;3])->f64{a.iter().zip(b).map(|(x,y)|x*y).sum()}
fn direction(yaw:f64,look:f32)->[f64;3]{let y=yaw.to_radians();let p=((f64::from(look)+180.).rem_euclid(360.)-180.).to_radians();[y.sin()*p.cos(),-p.sin(),y.cos()*p.cos()]}
fn miss(eye:[f64;3],dir:[f64;3],target:[f64;3])->(f64,f64){let v=sub(target,eye);let t=dot(v,dir).max(0.);let delta=std::array::from_fn(|i|v[i]-dir[i]*t);(dot(delta,delta).sqrt(),t)}
#[derive(Debug,PartialEq,Eq)]pub enum Aim { Reject, Body, Head }
pub fn aim(from:[f64;3],yaw:f64,look:f32,to:[f64;3],ranged:bool,head_claim:bool)->Aim{
    if from.iter().chain(to.iter()).any(|x|!x.is_finite())||!yaw.is_finite()||!look.is_finite(){return Aim::Reject;}
    let dir=direction(yaw,look);let dist=dot(sub(to,from),sub(to,from)).sqrt();
    if !dist.is_finite()||dist>if ranged{350.}else{4.6}{return Aim::Reject;}
    let tol=if ranged{(0.65+dist*0.012).min(2.0)}else{1.10};
    let mut body=false;let mut head=false;
    // Two camera heights cover standing and crouching approximately.
    for eye_h in [1.55,1.10]{let eye=[from[0],from[1]+eye_h,from[2]];
        for height in [0.35,0.65,0.95,1.25,1.55,1.75]{let (d,t)=miss(eye,dir,[to[0],to[1]+height,to[2]]);if t>0.0&&d<=tol{body=true;}}
        for height in [1.10,1.60,1.75]{let (d,t)=miss(eye,dir,[to[0],to[1]+height,to[2]]);if t>0.0&&d<=(tol*0.5).max(0.35){head=true;}}
    }
    if !body{Aim::Reject}else if head_claim&&head{Aim::Head}else{Aim::Body}
}
#[derive(Default)]pub struct Evidence { events: Vec<(f64,&'static str)>, last_combat: Option<f64> }
/// Ordinary gun shots are not rate-filtered. Inventory, aim and wall checks still run.
pub fn attack_timing_ok(ranged:bool,now:f64,last:f64,cooldown:f64)->bool{now.is_finite()&&(ranged||now-last>=cooldown)}
impl Evidence {
    pub fn observe_combat(&mut self,now:f64)->bool{if !now.is_finite()||self.last_combat.is_some_and(|t|now-t<2.){return false;}self.last_combat=Some(now);true}
    pub fn record(&mut self,now:f64,reason:&'static str)->bool{
        if !now.is_finite(){return false;}
        self.events.retain(|(t,_)| now>=*t && now-*t<=12.0);
        if self.events.last().is_some_and(|(t,_)|now-*t<0.45){return false;}
        self.events.push((now,reason));
        // Only repeat movement evidence can trigger an automatic session kick.
        self.events.iter().filter(|(_,r)|*r==reason).count()>=if matches!(reason,"wallhack"|"construction"){5}else{4}
    }
}
#[cfg(test)]mod tests{use super::*;
#[test]fn speed_budget(){let mut b=MotionBudget::new(0.);assert!(b.admit(0.,3.));assert!(!b.admit(0.,0.1));assert!(b.admit(0.1,0.9));assert!(!b.admit(0.1,0.2));assert!(!b.admit(10.,8.));}
#[test]fn sustained_normal_speed(){let mut b=MotionBudget::new(0.);for n in 1..100{assert!(b.admit(n as f64*0.05,0.45));}}
#[test]fn aim_rejects_behind_and_wrong_elevation(){assert_eq!(aim([0.;3],0.,0.,[0.,0.,20.],true,true),Aim::Head);assert_eq!(aim([0.;3],0.,0.,[0.,0.,-20.],true,false),Aim::Reject);assert_eq!(aim([0.;3],0.,0.,[0.,20.,20.],true,false),Aim::Reject);assert_eq!(aim([0.;3],0.,0.,[20.,0.,0.],true,false),Aim::Reject);}
#[test]fn gun_cadence_not_filtered(){assert!(attack_timing_ok(true,1.,1.,1.));assert!(attack_timing_ok(true,1.001,1.,1.));assert!(!attack_timing_ok(false,1.001,1.,1.));assert!(!attack_timing_ok(true,f64::NAN,1.,1.));}
#[test]fn repeated_wall_evidence(){let mut e=Evidence::default();for i in 1..5{assert!(!e.record(i as f64,"wallhack"));}assert!(e.record(5.,"wallhack"));}
#[test]fn repeat_only(){let mut e=Evidence::default();assert!(!e.record(1.,"speed"));assert!(!e.record(1.1,"speed"));assert!(!e.record(2.,"speed"));assert!(!e.record(3.,"speed"));assert!(e.record(4.,"speed"));assert!(!e.record(30.,"speed"));}
}
