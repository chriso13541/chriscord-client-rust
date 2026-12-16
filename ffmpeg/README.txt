The FFmpeg that's built into the app: windows/ffmpeg.exe.gz and
linux/ffmpeg.gz, whichever the app's being built for (see ../build.rs).
Made by build-ffmpeg.sh, from the Go client's recipe. The app unpacks it once
into its cache folder and runs it as a program of its own. Without the .gz,
the app looks for an ffmpeg beside it, then on the PATH.

FFmpeg with x264 is under the GNU GPL: each folder has its licence and where
its source is.
