"""Print the local time zone and the coming year of UTC offsets for the named ones.

QML's JavaScript engine has no time zone database.
"""

import json
import os
import sys
from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo


def offsets(name: str) -> list[list[int | None]]:
    """Each entry is [end in epoch milliseconds, minutes from UTC]; the last has no end."""
    zone = ZoneInfo(name)

    def minutes(moment: datetime) -> int:
        return int(moment.astimezone(zone).utcoffset().total_seconds() // 60)

    spans = []
    before = datetime.now(timezone.utc).replace(second=0, microsecond=0)
    for _ in range(400):
        after = before + timedelta(days=1)
        if minutes(after) != minutes(before):
            low, high = before, after
            while high - low > timedelta(minutes=1):
                middle = low + timedelta(minutes=(high - low) // timedelta(minutes=2))
                if minutes(middle) == minutes(before):
                    low = middle
                else:
                    high = middle
            spans.append([int(high.timestamp() * 1000), minutes(before)])
        before = after
    return [*spans, [None, minutes(before)]]


if __name__ == "__main__":
    print(json.dumps({
        "local": os.path.realpath("/etc/localtime").partition("zoneinfo/")[2],
        "zones": {name: offsets(name) for name in sys.argv[1:]},
    }))
