-- Background noise learned for each microphone, which the player takes out of its sound.
CREATE TABLE microphone_noise (
    source           TEXT PRIMARY KEY,               -- PulseAudio source name, as for gains
    profile          BLOB NOT NULL,                  -- the noise's strength per frequency (see projectm-noise)
    learned_at       INTEGER NOT NULL                -- milliseconds since the epoch
) STRICT;
