import QtQuick
import qs.services

// One highlight for a whole list. It appears under the first row and glides to the next.
Rectangle {
    id: root

    // The row it marks; null hides it where it is.
    property Item row
    property rect place

    function hover(item: Item, hovered: bool): void {
        if (hovered)
            row = item;
        else if (row === item)
            row = null;
    }

    x: left.value
    y: top.value
    width: wide.value
    height: tall.value
    radius: Quiet.rowRadius
    color: Quiet.field
    opacity: row ? 1 : 0

    Behavior on opacity {
        NumberAnimation {
            duration: Motion.ms(110)
        }
    }

    Binding on place {
        when: root.row !== null
        restoreMode: Binding.RestoreNone
        value: {
            const row = root.row;
            // Read so that the highlight follows a row that is moved, by itself or with what holds it.
            const _ = [row?.x, row?.y, row?.width, row?.height, row?.parent?.x, row?.parent?.y];
            return row ? row.mapToItem(root.parent, 0, 0, row.width, row.height) : root.place;
        }
    }

    Spring {
        id: left

        target: root.place.x
        animated: root.opacity > 0
    }

    Spring {
        id: top

        target: root.place.y
        animated: root.opacity > 0
    }

    Spring {
        id: wide

        target: root.place.width
        animated: root.opacity > 0
    }

    Spring {
        id: tall

        target: root.place.height
        animated: root.opacity > 0
    }
}
