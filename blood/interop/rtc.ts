// Serves a page to a real headless Firefox and bridges its SDP to the Blood probe.
import { spawn } from "bun"; import { mkdtempSync, rmSync, writeFileSync, existsSync, readFileSync } from "fs"; import { tmpdir } from "os";
const [bin, mb] = [process.argv[2], process.argv[3]]; const d = mkdtempSync(tmpdir() + "/rtc-"); let probe: any, done: any; const result = new Promise(r => done = r);
const page = `<script type=module>
const pc=new RTCPeerConnection(); const ch=pc.createDataChannel("sync2gether-stream",{ordered:true}); ch.binaryType="arraybuffer";
let n=0,bad=0,t0=0,seq=0,want=${mb}*1048576; const post=(p,b)=>fetch(p,{method:"POST",body:b});
ch.onopen=()=>{t0=performance.now(); ch.send(new Uint8Array([2,0,0,0,7]));};
ch.onmessage=e=>{const v=new DataView(e.data); if(v.getUint32(0)!==seq++)bad++; const u=new Uint8Array(e.data); for(let i=4;i<u.length;i+=997)if(u[i]!==((seq-1+i)&255))bad++; n+=u.length;
 if(n>=want){ch.send(new Uint8Array([3])); setTimeout(()=>post("/result",JSON.stringify({bytes:n,bad,messages:seq,mbps:n/1048576/((performance.now()-t0)/1000)})),200)}};
await pc.setLocalDescription(await pc.createOffer()); await new Promise(r=>{if(pc.iceGatheringState=="complete")r();pc.onicegatheringstatechange=()=>pc.iceGatheringState=="complete"&&r()});
const a=await (await post("/offer",pc.localDescription.sdp)).text(); await pc.setRemoteDescription({type:"answer",sdp:a});
</script>`;
const s = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(q) { const p = new URL(q.url).pathname;
  if (p == "/offer") { writeFileSync(d + "/offer", await q.text()); probe = spawn([bin, d + "/offer", d + "/answer", mb], { stdout: "inherit", stderr: "inherit" });
    for (let i = 0; i < 100 && !existsSync(d + "/answer.ok"); i++) await Bun.sleep(50); return new Response(readFileSync(d + "/answer")); }
  if (p == "/result") { done(await q.text()); return new Response("ok"); } return new Response(page, { headers: { "content-type": "text/html" } }); } });
const ff = spawn(["firefox", "--headless", "--no-remote", "--profile", d, `http://127.0.0.1:${s.port}/`], { stdout: "ignore", stderr: "ignore" });
console.log("browser:", await Promise.race([result, Bun.sleep(50000).then(() => "TIMED OUT")]));
if (probe) console.log("probe exit:", await Promise.race([probe.exited, Bun.sleep(5000).then(() => "still running")]));
ff.kill(); await ff.exited; probe?.kill(); s.stop(true); rmSync(d, { recursive: true, force: true }); process.exit(0);
