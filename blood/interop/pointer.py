import os, socket, struct, time
class Pointer:
    def __init__(s, wide=1920, high=1080):
        s.wide,s.high=wide,high
        s.c=socket.socket(socket.AF_UNIX); s.c.connect(os.path.join(os.environ['XDG_RUNTIME_DIR'],os.environ['WAYLAND_DISPLAY']))
        s.send(1,1,struct.pack('=I',2)); s.send(1,0,struct.pack('=I',3))
        found={}; data=b''; done=False
        while not done:
            data+=s.c.recv(65536)
            while len(data)>=8:
                obj,word=struct.unpack('=II',data[:8]); size=word>>16
                if len(data)<size: break
                body=data[8:size]; op=word&0xffff; data=data[size:]
                if obj==2 and op==0:
                    name,n=struct.unpack('=II',body[:8]); text=body[8:8+n-1].decode(); found[text]=name
                if obj==3: done=True
        text=b'zwlr_virtual_pointer_manager_v1\0'; pad=text+b'\0'*(-len(text)%4)
        s.send(2,0,struct.pack('=II',found['zwlr_virtual_pointer_manager_v1'],len(text))+pad+struct.pack('=II',1,4))
        s.send(4,0,struct.pack('=II',0,5))
    def send(s,obj,op,body): s.c.sendall(struct.pack('=II',obj,(len(body)+8)<<16|op)+body)
    def now(s): return int(time.monotonic()*1000)&0xffffffff
    def move(s,x,y):
        s.send(5,1,struct.pack('=IIIII',s.now(),int(x),int(y),s.wide,s.high)); s.send(5,4,b'')
    def button(s,down): s.send(5,2,struct.pack('=III',s.now(),0x110,1 if down else 0)); s.send(5,4,b'')
    def click(s,x,y):
        s.move(x-3,y); time.sleep(.05); s.move(x,y); time.sleep(.08); s.button(True); time.sleep(.06); s.button(False); time.sleep(.15)
