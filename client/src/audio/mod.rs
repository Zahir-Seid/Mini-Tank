//! Original generated sound assets and playback.
//!
//! The WAV files are synthesized by `scripts/generate_audio.py`; see
//! `docs/assets.md`. Audio is best-effort: a machine without an audio device
//! still runs the game, it just stays silent.

use std::collections::HashMap;

use ply_engine::prelude::{
    PlaySoundParams, Sound as MacroSound, load_sound, play_sound, set_sound_volume, stop_sound,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    Shot,
    Explosion,
    Hit,
    Pickup,
    Flag,
    RoundOver,
    MatchOver,
    Click,
}

const FILES: &[(Sound, &str)] = &[
    (Sound::Shot, "assets/audio/shot.wav"),
    (Sound::Explosion, "assets/audio/explosion.wav"),
    (Sound::Hit, "assets/audio/hit.wav"),
    (Sound::Pickup, "assets/audio/pickup.wav"),
    (Sound::Flag, "assets/audio/flag.wav"),
    (Sound::RoundOver, "assets/audio/round.wav"),
    (Sound::MatchOver, "assets/audio/match.wav"),
    (Sound::Click, "assets/audio/click.wav"),
];

const MUSIC: &str = "assets/audio/music.wav";

pub struct AudioEngine {
    sounds: HashMap<Sound, MacroSound>,
    music: Option<MacroSound>,
    master: f32,
    effects: f32,
    music_volume: f32,
    music_started: bool,
    unlocked: bool,
}

impl AudioEngine {
    pub async fn load() -> Self {
        let mut sounds = HashMap::new();
        for (kind, path) in FILES {
            match load_sound(path).await {
                Ok(sound) => {
                    sounds.insert(*kind, sound);
                }
                Err(error) => eprintln!("audio: could not load {path}: {error:?}"),
            }
        }
        let music = match load_sound(MUSIC).await {
            Ok(sound) => Some(sound),
            Err(error) => {
                eprintln!("audio: could not load {MUSIC}: {error:?}");
                None
            }
        };
        Self {
            sounds,
            music,
            master: 0.8,
            effects: 0.8,
            music_volume: 0.5,
            music_started: false,
            unlocked: false,
        }
    }

    pub fn set_volumes(&mut self, master: f32, effects: f32, music: f32) {
        self.master = master;
        self.effects = effects;
        self.music_volume = music;
        if let Some(music) = &self.music {
            set_sound_volume(music, self.master * self.music_volume);
        }
    }

    pub fn play(&self, kind: Sound) {
        if let Some(sound) = self.sounds.get(&kind) {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: self.master * self.effects,
                },
            );
        }
    }

    /// Browsers only allow audio after a user gesture: call this from the
    /// first click. It is a no-op afterwards.
    pub fn unlock(&mut self) {
        if self.unlocked {
            return;
        }
        self.unlocked = true;
        self.play(Sound::Click);
        self.start_music();
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked
    }

    pub fn start_music(&mut self) {
        if self.music_started {
            return;
        }
        if let Some(music) = &self.music {
            let volume = self.master * self.music_volume;
            set_sound_volume(music, volume);
            play_sound(
                music,
                PlaySoundParams {
                    looped: true,
                    volume,
                },
            );
            self.music_started = true;
        }
    }

    pub fn stop_music(&mut self) {
        if let Some(music) = &self.music {
            stop_sound(music);
        }
        self.music_started = false;
    }
}
