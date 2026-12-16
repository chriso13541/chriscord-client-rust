# str0m, with one number changed

This is [str0m](https://github.com/algesten/str0m) 0.26.0 from crates.io
(MIT or Apache-2.0), without its tests and examples. `[patch.crates-io]` in the
main `Cargo.toml` puts it in the place of the published one.

The change: `MAX_MISORDER` in `src/streams/register_nack.rs`, 2000 where it was
100. It's how many packets behind the newest one may come and still be taken,
and how far back lost ones are asked for again. A shared screen at 1080p60 is
around 900 packets a second, so 100 was a tenth of a second: less than a lost
packet often takes to be asked for and sent again. With 5 packets in 100 lost,
that was 31 to 40 pictures a second instead of 57.

When a newer str0m lets that be set, this folder and the patch can go.
