import QtQuick

Column {
    id: reports
    required property string selected
    signal choose(string value)
    spacing: 14

    SetupChoices {
        width: parent.width
        items: [
            {id: "send", title: I18n.tr("Send"),
                detail: I18n.tr("Shares where a program failed, its version and the computer model publicly on GitHub")},
            {id: "never", title: I18n.tr("Don't send")}
        ]
        selected: reports.selected
        onChoose: value => reports.choose(value)
    }
    SetupHint {
        x: 16
        width: parent.width - 32
        text: I18n.tr("Never your files, passwords or name. You can change this in Settings › Privacy & Security.")
    }
}
