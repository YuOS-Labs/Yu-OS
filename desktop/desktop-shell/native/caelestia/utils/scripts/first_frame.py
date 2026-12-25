#!/usr/bin/env python3
"""Save the frame a video wallpaper starts on.

Arguments: the video, the second it starts at and the JPEG to write.
"""

from pathlib import Path
import sys

import gi

gi.require_version("Gst", "1.0")
from gi.repository import Gst


WAIT = 30 * Gst.SECOND


def first_frame(video: Path, start: float) -> bytes:
    Gst.init(None)
    player = Gst.parse_launch(
        "uridecodebin name=video ! videoconvert ! videoflip video-direction=auto"
        " ! video/x-raw,format=RGB ! jpegenc quality=95 ! appsink name=frame"
    )
    player.get_by_name("video").props.uri = video.as_uri()
    player.set_state(Gst.State.PAUSED)
    player.get_state(WAIT)
    player.seek_simple(
        Gst.Format.TIME, Gst.SeekFlags.FLUSH | Gst.SeekFlags.ACCURATE, round(start * Gst.SECOND)
    )
    frame = player.get_by_name("frame").emit("try-pull-preroll", WAIT).get_buffer()
    jpeg = frame.extract_dup(0, frame.get_size())
    player.set_state(Gst.State.NULL)
    return jpeg


video, picture = Path(sys.argv[1]), Path(sys.argv[3])
if not picture.exists() or picture.stat().st_mtime < video.stat().st_ctime:
    jpeg = first_frame(video, float(sys.argv[2]))
    picture.parent.mkdir(parents=True, exist_ok=True)
    draft = picture.with_suffix(".new")
    draft.write_bytes(jpeg)
    draft.replace(picture)
