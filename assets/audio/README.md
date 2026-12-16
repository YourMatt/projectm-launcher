# Default preview audio

`default-preview.wav` drives the preview clips, thumbnails and intensity scores when the user
hasn't chosen their own clip (see "Preview audio" in the spec). Users can pick their own in
preferences or during onboarding.

A synthetic 10-second track: a kick drum every 0.5 s, a stepping bass line, hi-hats and slow tones.
16-bit stereo PCM, 44.1 kHz. It is generated entirely by ffmpeg, so it carries no third-party
rights. This command reproduces it byte for byte:

```sh
ffmpeg -f lavfi -i "aevalsrc='0.8*sin(2*PI*(50+120*exp(-30*mod(t,0.5)))*t)*exp(-8*mod(t,0.5)) + 0.3*sin(2*PI*55*(1+floor(mod(t,4)))*t)*(0.5+0.5*sin(2*PI*0.25*t)) + 0.15*(random(0)*2-1)*exp(-40*mod(t+0.25,0.5)) + 0.1*sin(2*PI*880*t)*sin(2*PI*0.5*t)|0.8*sin(2*PI*(50+120*exp(-30*mod(t,0.5)))*t)*exp(-8*mod(t,0.5)) + 0.3*sin(2*PI*55*(1+floor(mod(t,4)))*t)*(0.5+0.5*cos(2*PI*0.25*t)) + 0.15*(random(1)*2-1)*exp(-40*mod(t+0.25,0.5)) + 0.1*sin(2*PI*660*t)*cos(2*PI*0.5*t)':s=44100:d=10" default-preview.wav
```
