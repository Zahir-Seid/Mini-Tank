# Assets

Everything the client ships is original or openly licensed. No third-party
game art, music or sound effects.

## Audio

`client/assets/audio/*.wav` are synthesized by `scripts/generate_audio.py`
(mono, 22050 Hz, 16-bit):

| file | used for |
| --- | --- |
| `shot.wav` | a new bullet appears |
| `explosion.wav` | `tank_destroyed` |
| `hit.wav` | `bullet_hit`, `shield_absorbed` |
| `pickup.wav` | `powerup_picked` |
| `flag.wav` | flag picked / dropped / returned / captured |
| `round.wav` | `round_over` |
| `match.wav` | `match_over` |
| `click.wav` | first user gesture (audio unlock) |
| `music.wav` | 8 s looping menu/match track |

The generator is deterministic (fixed noise seed), so rerunning it reproduces
the exact files.

## Fonts

`client/assets/fonts/NotoSans-Regular.ttf` and `NotoSansMono-Regular.ttf` are
Noto Sans (SIL Open Font License), copied from the system font directory for
the debug UI.

## Art

All in-game art is procedural: circles, rectangles and lines drawn at runtime
with the palette in `client/src/ui/theme.rs`. Every tank also carries a number
or team badge so colour is never the only signal.
