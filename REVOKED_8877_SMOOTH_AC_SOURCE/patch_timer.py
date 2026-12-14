#!/usr/bin/env python3
"""Lucky wheel stage 3: round timer, spin result, scrap payout.
Run from REVOKED_8877_SMOOTH_AC_SOURCE:  python3 ../patch_timer.py
Checks anchors first; on any mismatch prints FAIL and changes nothing."""
import shutil, sys

F = "rust_state/src/bin/game_server_test.rs"
A_TICK = "fn tick(&mut self,now:f64){"
A_OPEN = "fn lucky_open(&mut self,p:&mut Peer,id:u32,now:f64)"

METHOD = r'''fn lucky_tick(&mut self,now:f64){
  struct R{phase:u8,until:f64,win:usize,bets:Vec<(u32,usize,u32)>,say:f64}
    static L:std::sync::Mutex<R>=std::sync::Mutex::new(R{phase:0,until:0.,win:0,bets:Vec::new(),say:0.});
      const NUMS:[u32;5]=[1,3,5,10,20];
        const W:[u32;5]=[24,15,7,4,2];
          const BET:f64=30.;const SPIN:f64=8.;const PAY:f64=12.;
            const STAKE_BACK:bool=false;
              let terms:Vec<u32>=self.game.special.boxes.iter().filter(|(_,b)|b.panel=="terminal").map(|(&id,_)|id).collect();
                if terms.is_empty(){return;}
                  let mut st=L.lock().unwrap_or_else(|e|e.into_inner());
                    let mut msg:Option<String>=None;
                      if st.phase==0{
                         st.phase=1;st.until=now+BET;st.say=now;msg=Some(format!("Казино: ставки открыты, {} с",BET as u32));
                           }else if now>=st.until{
                              match st.phase{
                                  1=>{
                                       let mut bets=Vec::new();
                                            for &id in &terms{if let Some(b)=self.game.special.boxes.get(&id){for k in 0..5u8{if let Some(it)=b.slots.get(&k).filter(|i|i.name=="scrap"){bets.push((id,k as usize,it.amount));}}}}
                                                 let mut r=self.game.special.randint(0,51);let mut win=0usize;
                                                      for (i,w) in W.iter().enumerate(){if r<*w{win=i;break;}r-=*w;}
                                                           eprintln!("LUCKY SPIN win={} bets={}",NUMS[win],bets.len());
                                                                msg=Some(format!("Казино: колесо вращается, ставок: {}",bets.len()));
                                                                     st.bets=bets;st.win=win;st.phase=2;st.until=now+SPIN;
                                                                         }
                                                                             2=>{
                                                                                  let win=st.win;let bets=std::mem::take(&mut st.bets);
                                                                                       let mut paid=0u32;let mut touched:Vec<u32>=Vec::new();
                                                                                            for (id,k,amt) in bets{
                                                                                                  let key=k as u8;
                                                                                                        let cur=self.game.special.boxes.get(&id).and_then(|b|b.slots.get(&key)).filter(|i|i.name=="scrap").map(|i|i.amount).unwrap_or(0);
                                                                                                              let stake=cur.min(amt);if stake==0{continue;}
                                                                                                                    let add=if k==win{stake*NUMS[k]+if STAKE_BACK{stake}else{0}}else{0};
                                                                                                                          let new=(cur-stake+add).min(1000);
                                                                                                                                let item=self.game.catalog.item("scrap",new,-1);
                                                                                                                                      if let Some(b)=self.game.special.boxes.get_mut(&id){
                                                                                                                                             if new==0{b.slots.remove(&key);}else if let Some(it)=item{b.slots.insert(key,it);}
                                                                                                                                                   }
                                                                                                                                                         paid+=add;if !touched.contains(&id){touched.push(id);}
                                                                                                                                                              }
                                                                                                                                                                   for id in touched{let _=self.box_update(None,id,now);}
                                                                                                                                                                        eprintln!("LUCKY PAYOUT win={} paid={}",NUMS[win],paid);
                                                                                                                                                                               msg=Some(format!("Казино: выпало {}. Выплачено скрапа: {}. Что осталось в слоте, пойдёт в следующий раунд ставкой",NUMS[win],paid));
                                                                                                                                                                                  st.phase=3;st.until=now+PAY;
                                                                                                                                                                                      }
                                                                                                                                                                                          _=>{st.phase=1;st.until=now+BET;st.say=now;msg=Some(format!("Казино: ставки открыты, {} с",BET as u32));}
                                                                                                                                                                                             }
                                                                                                                                                                                               }else if st.phase==1&&now-st.say>=10.&&st.until-now>3.{
                                                                                                                                                                                                  st.say=now;msg=Some(format!("Казино: до вращения {} с",(st.until-now).ceil() as u32));
                                                                                                                                                                                                    }
                                                                                                                                                                                                      drop(st);
                                                                                                                                                                                                        if let Some(t)=msg{
                                                                                                                                                                                                           for q in self.peers.values().filter(|q|q.initialized&&q.player.open_box.map_or(false,|id|terms.contains(&id))){
                                                                                                                                                                                                               if let Ok(m)=self.wire.server_chat(q.player.id,&t){let _=q.out.send(vec![m],now);}
                                                                                                                                                                                                                  }
                                                                                                                                                                                                                    }
                                                                                                                                                                                                                     }
                                                                                                                                                                                                                      '''

                                                                                                                                                                                                                      s = open(F, encoding="utf-8").read()
                                                                                                                                                                                                                      if "fn lucky_tick" in s:
                                                                                                                                                                                                                          print("SKIP already patched"); sys.exit(0)
                                                                                                                                                                                                                          ok = True
                                                                                                                                                                                                                          for name, a in (("tick", A_TICK), ("lucky_open", A_OPEN)):
                                                                                                                                                                                                                              n = s.count(a)
                                                                                                                                                                                                                                  if n != 1:
                                                                                                                                                                                                                                          print(f"FAIL anchor {name}: found {n}, expected 1"); ok = False
                                                                                                                                                                                                                                          if not ok:
                                                                                                                                                                                                                                              sys.exit(1)
                                                                                                                                                                                                                                              shutil.copyfile(F, F + ".bak_timer")
                                                                                                                                                                                                                                              s = s.replace(A_OPEN, METHOD + A_OPEN, 1)
                                                                                                                                                                                                                                              s = s.replace(A_TICK, A_TICK + "self.lucky_tick(now);", 1)
                                                                                                                                                                                                                                              open(F, "w", encoding="utf-8").write(s)
                                                                                                                                                                                                                                              print("OK patched; backup:", F + ".bak_timer")
