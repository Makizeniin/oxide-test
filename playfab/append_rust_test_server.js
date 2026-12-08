/* Append AFTER existing handlers.GetServersList definition; publish new LIVE revision.
   Keeps current servers, uses a separate heartbeat key, never reports fictitious RTT. */
(function(){
    var original=handlers.GetServersList;
    if(typeof original !== 'function') throw Error('GetServersList missing');
    handlers.GetServersList=function(args,context){
        var result=original(args,context);
        if(!result || !Array.isArray(result.servers)) return result;
        var d=null;
        try { var data=server.GetTitleData({Keys:['server_stats_rust_test_1x']}).Data||{}; d=JSON.parse(data.server_stats_rust_test_1x||'null'); } catch(e){d=null;}
        var now=Math.floor(Date.now()/1000);
        var fresh=!!(d&&d.server_id==='rust_test_1x'&&d.port===7798&&d.online===true&&typeof d.updated_at==='number'&&isFinite(d.updated_at)&&d.updated_at<=now+10&&now-d.updated_at<=90&&d.capacity===8&&typeof d.players==='number'&&isFinite(d.players)&&d.players>=0&&d.players<=8);
        // Do not overwrite or duplicate a production endpoint.
        if(result.servers.some(function(s){return s.id==='rust_test_1x'||(s.ip==='92.5.239.174'&&Number(s.port)===7798);}))return result;
        result.servers.push({id:'rust_test_1x',ip:'92.5.239.174',port:7798,name:d&&typeof d.name==='string'&&d.name.length<=128&&d.name.trim()?d.name:'[TEST] REVOKED SURVIVAL RUST 1X',players:fresh?Math.floor(d.players):0,capacity:8,online:fresh,status:fresh?'online':'offline',ping:-1,ping_available:false,prime:0,favourite:false,last_played:0,friends:0});
        return result;
    };
})();
