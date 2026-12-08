const assert=require('assert'),fs=require('fs'),vm=require('vm');
let now=Math.floor(Date.now()/1000), stats={server_id:'rust_recovery_1x',port:7796,online:true,updated_at:now,capacity:8,players:12,name:'stale'},presence={updated_at:now,accounts:['ABC','ABC','DEF']};
const box={currentPlayerId:'ME',handlers:{GetServersList:()=>({servers:[{id:'other',port:7778},{id:'rust_recovery_1x',port:7796}]})},server:{GetTitleData:()=>({Data:{server_stats_rust_recovery_1x:JSON.stringify(stats)}}),GetUserReadOnlyData:({PlayFabId})=>{assert.equal(PlayFabId,'ME');return {Data:{revoked_last_rust_recovery_1x:{Value:String(now-10)}}};},GetFriendsList:()=>({Friends:[{FriendPlayFabId:'ABC'},{FriendPlayFabId:'DEF'}]}),GetUserInternalData:()=>({Data:{rv_ok_ABC:{Value:'1'}}}),GetTitleInternalData:()=>({Data:{revoked_presence_rust_recovery_1x:JSON.stringify(presence)}})}};
vm.runInNewContext(fs.readFileSync(__dirname+'/REVISION_GLOBAL_2026.js','utf8'),box);
let run=()=>box.handlers.GetServersList({PlayFabId:'BAD'},{}).servers;let rows=run();assert.equal(rows.length,2);let g=rows[1];assert.equal(g.name,'[GLOBAL] SURVIVAL 10X');assert.equal(g.capacity,80);assert.equal(g.players,12);assert.equal(g.friends,1);assert.equal(g.last_played,now-10);assert(!JSON.stringify(g).includes('ABC'));assert.equal(box.handlers.GetRecoveryServerConfig().capacity,g.capacity);assert.equal(typeof box.handlers.SendFriendRequest,'function');presence.updated_at-=91;assert.equal(run()[1].friends,0);stats.updated_at-=91;assert.equal(run()[1].online,false);box.currentPlayerId='';assert.equal(run()[1].name,g.name);assert.equal(run()[1].last_played,0);console.log('GLOBAL revision PASS');
// Applying the revised wrapper twice must not stack it, and prior failures must not hide GLOBAL.
box.handlers.GetServersList=()=>{throw Error('old list error');};
vm.runInNewContext(fs.readFileSync(__dirname+'/append_global_2026.js','utf8'),box);
assert.equal(run().length,1);assert.equal(run()[0].name,g.name);
vm.runInNewContext(fs.readFileSync(__dirname+'/append_global_2026.js','utf8'),box);
assert.equal(run().length,1);console.log('GLOBAL error and duplicate wrapper PASS');
