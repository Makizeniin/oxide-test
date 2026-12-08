const assert=require('assert'),fs=require('fs'),vm=require('vm');
let now=Math.floor(Date.now()/1000),stats={server_id:'rust_test_1x',port:7798,online:true,updated_at:now,capacity:8,players:2,name:'RUST TEST'};
const sandbox={handlers:{GetServersList:()=>({servers:[{id:'survival_1x',port:7778}]})},server:{GetTitleData:()=>({Data:{server_stats_rust_test_1x:JSON.stringify(stats)}})}};
vm.runInNewContext(fs.readFileSync(__dirname+'/append_rust_test_server.js','utf8'),sandbox);
let run=()=>sandbox.handlers.GetServersList({},{}).servers;assert.equal(run().length,2);assert.equal(run()[0].port,7778);assert.equal(run()[1].players,2);assert.equal(run()[1].name,'RUST TEST');assert.equal(run()[1].ping,-1);assert.equal(run()[1].online,true);stats.updated_at-=91;assert.equal(run()[1].online,false);stats.updated_at=now;stats.online=false;assert.equal(run()[1].online,false);stats.online=true;stats.port=7778;assert.equal(run()[1].online,false);console.log('serverlist test PASS');
