//! Session-local DEV movement, based on SOLO sess_3.admin_motion/fly_motion.
use crate::session::Move;
use std::io;
#[derive(Debug,Clone,Copy)]
pub struct Mode {pub fly:bool,pub noclip:bool,pub speed:f64}
impl Default for Mode{fn default()->Self{Self{fly:false,noclip:false,speed:1.}}}
impl Mode{
 pub fn active(self)->bool{self.fly||self.noclip||self.speed!=1.}
 pub fn flying(self)->bool{self.fly||self.noclip}
 pub fn speed_arg(arg:Option<&str>)->io::Result<f64>{let n=match arg{None=>2.,Some("off")=>1.,Some(v)=>v.replace(',',".").parse::<f64>().map_err(|_|io::Error::other("/speed <0.1–20>|off"))?};if !n.is_finite(){return Err(io::Error::other("Недопустимая скорость"));}Ok(n.clamp(0.1,20.))}
 pub fn delta(self,m:&Move,look:f32,dt:f64)->[f64;3]{
  let (sy,cy)=m.yaw.to_radians().sin_cos();let [x,_,z]=m.direction;
  let mag=x.hypot(z);let (x,z)=if mag>0.1{(x/mag.max(1.),z/mag.max(1.))}else{(0.,0.)};
  if self.flying(){let pitch=-((f64::from(look)+180.).rem_euclid(360.)-180.).clamp(-89.,89.).to_radians();let d=18.*self.speed*dt;let f=z*d;let s=x*d;[f*pitch.cos()*sy+s*cy,f*pitch.sin(),f*pitch.cos()*cy-s*sy]}
  else{let [mut vx,_,mut vz]=m.velocity;if vx.hypot(vz)<0.3{vx=(x*cy+z*sy)*5.;vz=(-x*sy+z*cy)*5.;}let cap=(vx.hypot(vz)/9.).max(1.);[vx/cap*dt*self.speed,0.,vz/cap*dt*self.speed]}
 }
}
#[cfg(test)]mod tests{use super::*;fn input()->Move{Move{state:0,position:[0.;3],direction:[0.,0.,1.],velocity:[0.;3],yaw:0.}}
 #[test]fn flight_uses_stick_not_velocity(){let mut m=input();m.direction=[0.;3];m.velocity=[100.,-20.,100.];assert_eq!(Mode{fly:true,..Mode::default()}.delta(&m,0.,0.1),[0.;3]);}
 #[test]fn flight_pitch_and_diagonal(){let mode=Mode{fly:true,..Mode::default()};let d=mode.delta(&input(),-45.,0.1);assert!(d[1]>1.2&&d[2]>1.2);let mut m=input();m.direction=[1.,0.,1.];let d=mode.delta(&m,0.,0.1);assert!((d[0].hypot(d[2])-1.8).abs()<1e-8);}
 #[test]fn speed_parse(){assert_eq!(Mode::speed_arg(None).unwrap(),2.);assert_eq!(Mode::speed_arg(Some("off")).unwrap(),1.);assert_eq!(Mode::speed_arg(Some("100")).unwrap(),20.);assert!(Mode::speed_arg(Some("NaN")).is_err());}
}
