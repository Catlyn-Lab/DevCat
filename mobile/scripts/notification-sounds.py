#!/usr/bin/env python3
# DevCat's own notification sounds (two small robot voices), made here so nobody else's sound is in
# the app: `python3 notification-sounds.py` writes devcat_needs.wav and devcat_update.wav into the
# current folder (needs numpy). As .ogg they are in
# src-tauri/plugins/keepalive/android/src/main/res/raw/:
#   ffmpeg -i devcat_needs.wav -ac 2 -strict -2 -c:a vorbis devcat_needs.ogg
# A channel keeps the sound it was made with: a new sound needs a new channel id (KeepAlivePlugin.kt).
import numpy as np, wave
R=44100
def env(n,a=.004,r=.05):
    e=np.ones(n);A=int(a*R);r=min(int(r*R),n-A);e[:A]=np.linspace(0,1,A);e[-r:]=np.linspace(1,0,r)**1.6;return e
def beep(f0,f1,d,ring=70,amp=.8):
    n=int(d*R);t=np.arange(n)/R;f=np.geomspace(f0,f1,n);ph=2*np.pi*np.cumsum(f)/R
    # a hollow square-like voice with FM, ring modulated: a small robot
    x=sum(np.sin(k*ph+ (1.4*np.sin(ph*.5) if k==1 else 0))/k for k in (1,3,5))
    x*=.62+.38*np.sign(np.sin(2*np.pi*ring*t))
    return amp*x/1.5*env(n)
gap=lambda d:np.zeros(int(d*R))
def out(name,parts):
    x=np.concatenate(parts+[gap(.05)])
    # a short metallic echo, then few bits
    y=np.concatenate([x,gap(.25)]);
    for d,g in ((.061,.28),(.113,.14)): k=int(d*R);y[k:k+len(x)]+=g*x
    h=3;y=np.repeat(y[::h],h)[:len(y)];y=np.round(y*24)/24
    # soften what is left above 7 kHz
    k=np.hanning(9);y=np.convolve(y,k/k.sum(),"same");y*=.82/np.abs(y).max()
    w=wave.open(name+'.wav','wb');w.setnchannels(1);w.setsampwidth(2);w.setframerate(R);w.writeframes((y*32767).astype('<i2').tobytes());w.close();print(name,round(len(y)/R,2),'s rms',round(float(np.sqrt((y**2).mean())),3))
# needs you: "bi-di-BOOP?" going up, twice the last
out('devcat_needs',[beep(660,660,.085),gap(.03),beep(880,880,.085),gap(.03),beep(620,1480,.20,ring=46),gap(.05),beep(1320,1320,.10,ring=90)])
# an update: "di-doo", going down, short
out('devcat_update',[beep(1175,1175,.07),gap(.025),beep(900,700,.15,ring=52)])
