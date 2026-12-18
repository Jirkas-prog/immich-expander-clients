//! Exercise the encrypted status handshake and native multipart serialization.
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const {connect} = require("node:net");
const {once} = require("node:events");
const magic = Buffer.from("IXA1");

async function main(){
  const form=new FormData();
  form.append("entries",JSON.stringify({clip:{visual:{modelName:"example"}}}));
  form.append("image",new Blob([new Uint8Array([0x42,0x65,0x6E])]));
  const request = new Request("http://127.0.0.1/predict", {method:"POST",body:form});
  const ct=Buffer.from(request.headers.get("content-type"));
  const head=Buffer.alloc(3);head[0]=1;head.writeUInt16BE(ct.length,1);
  process.stdout.write(Buffer.concat([head,ct,Buffer.from(await request.arrayBuffer())]).toString("base64"));

  const socket=connect(Number(process.argv[2]),"127.0.0.1");
  socket.setTimeout(8000,()=>socket.destroy(new Error("timeout")));
  await once(socket,"connect");
  socket.write(magic);
  let data=Buffer.alloc(0);
  const read=async n=>{
    while(data.length<n){
      const [chunk]=await once(socket,"data");
      data=Buffer.concat([data,chunk]);
    }
    const result=data.subarray(0,n);
    data=data.subarray(n);
    return result;
  };
  const hello=await read(36);
  assert.deepEqual(hello.subarray(0,4),magic);
  const key=crypto.createHmac("sha256","test-only").update("expander/ai/v1").update(hello.subarray(4)).digest();
  const nonce=Buffer.alloc(12);
  const cipher=crypto.createCipheriv("aes-256-gcm",key,nonce);
  cipher.setAAD(magic);
  const payload=Buffer.concat([cipher.update(Buffer.from([0])),cipher.final(),cipher.getAuthTag()]);
  const length=Buffer.alloc(4);length.writeUInt32BE(payload.length);
  socket.write(Buffer.concat([length,payload]));
  const size=(await read(4)).readUInt32BE();
  assert.ok(size>16&&size<2048);
  const reply=await read(size);
  nonce[11]=1;
  const decrypt=crypto.createDecipheriv("aes-256-gcm",key,nonce);
  decrypt.setAAD(magic);
  decrypt.setAuthTag(reply.subarray(-16));
  const result=Buffer.concat([decrypt.update(reply.subarray(0,-16)),decrypt.final()]);
  assert.equal(result.readUInt16BE(),200);
  assert.deepEqual(JSON.parse(result.subarray(2)),{ready:true,tasks:[1,2],active:0,limit:1});
  socket.destroy();
}
main().catch(e=>{console.error(e.message);process.exit(1)});
