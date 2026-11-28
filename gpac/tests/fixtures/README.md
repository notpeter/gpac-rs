# AAC fixture

`tone.aac` is a generated 997 Hz mono tone: four AAC-LC ADTS frames, 48 kHz,
511 bytes. No third-party recording is included. Generated with FFmpeg:

```sh
ffmpeg -f lavfi -i 'sine=frequency=997:sample_rate=48000:duration=0.064' \
  -ac 1 -c:a aac -b:a 32k -fflags +bitexact -flags:a +bitexact -f adts tone.aac
```

Tests use the checked-in bytes and do not require FFmpeg. They independently
parse the ADTS lengths and resulting MP4 sample sizes/media payload, then check
that extracting ADTS again preserves all four encoded payloads. No decoder or
external codec is needed by the GPAC build.
