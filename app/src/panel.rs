//! The panel, drawn with Slint.

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, ComboBox, Switch, ListView, Palette } from "std-widgets.slint";

    export struct Entry { kind: string, text: string }

    component Line inherits Rectangle {
        in property <Entry> entry;
        property <bool> mine: entry.kind == "you";
        property <bool> bad: entry.kind == "error" || entry.kind == "denied";
        height: words.preferred-height + 14px;
        Rectangle {
            x: 0; y: 3px;
            width: parent.width; height: parent.height - 6px;
            border-radius: 8px;
            background: mine ? #2b4a7a : entry.kind == "say" ? #24303a : entry.kind == "result" ? #1f3a2a : bad ? #4a2626 : transparent;
        }
        words := Text {
            x: 10px; y: 7px;
            width: parent.width - 20px;
            text: entry.text;
            wrap: word-wrap;
            font-size: entry.kind == "step" || entry.kind == "note" ? 12px : 13px;
            color: entry.kind == "step" || entry.kind == "note" ? #9aa4b2 : #eef1f5;
        }
    }

    export component Panel inherits Window {
        title: "Updraft";
        preferred-width: 380px;
        preferred-height: 640px;
        min-width: 300px;
        min-height: 360px;
        always-on-top: true;
        background: #14171c;

        in property <[Entry]> entries;
        in property <string> phase: "ready";
        in property <string> planner;
        in property <string> question;
        in property <bool> busy;
        in-out property <string> mode: "dry-run";
        in-out property <bool> live-on;
        callback submit(string);
        callback stop();
        callback mode-picked(string);
        callback live-toggled(bool);
        callback answered(bool);

        public function scroll-to-end() {
            list.content-y = min(0px, list.visible-height - list.content-height);
        }

        init => { Palette.color-scheme = ColorScheme.dark; }

        VerticalLayout {
            padding: 12px;
            spacing: 8px;

            HorizontalLayout {
                spacing: 8px;
                Text { text: "Updraft"; font-size: 17px; font-weight: 700; color: white; vertical-alignment: center; }
                Rectangle {
                    horizontal-stretch: 1;
                    Text {
                        x: 0; width: parent.width; height: parent.height;
                        text: root.phase;
                        color: root.phase == "hearing" ? #7fd18b : root.phase == "working" || root.phase == "thinking" ? #e6c36a : #8a93a0;
                        vertical-alignment: center;
                        overflow: elide;
                    }
                }
                ComboBox {
                    width: 110px;
                    model: ["dry-run", "drive", "guide"];
                    current-value <=> root.mode;
                    selected(value) => { root.mode-picked(value); }
                }
            }

            HorizontalLayout {
                spacing: 8px;
                Switch {
                    text: "Live";
                    checked <=> root.live-on;
                    toggled => { root.live-toggled(self.checked); }
                }
                Text { text: root.planner; color: #6f7885; font-size: 11px; vertical-alignment: center; horizontal-alignment: right; overflow: elide; horizontal-stretch: 1; }
            }

            list := ListView {
                vertical-stretch: 1;
                for entry in root.entries: Line { entry: entry; }
            }

            if root.question != "": Rectangle {
                border-radius: 8px;
                background: #3a3320;
                VerticalLayout {
                    padding: 10px;
                    spacing: 8px;
                    Text { text: root.question; wrap: word-wrap; color: #f3e6bd; font-size: 13px; }
                    HorizontalLayout {
                        spacing: 8px;
                        Button { text: "Yes"; primary: true; clicked => { root.answered(true); } }
                        Button { text: "No"; clicked => { root.answered(false); } }
                    }
                }
            }

            HorizontalLayout {
                spacing: 8px;
                request := LineEdit {
                    placeholder-text: root.live-on ? "Type, or hold the talk key and speak" : "What should I do?";
                    accepted(text) => {
                        if (text != "") { root.submit(text); self.text = ""; }
                    }
                }
                Button {
                    text: root.busy ? "Stop" : "Send";
                    clicked => {
                        if (root.busy) { root.stop(); } else if (request.text != "") { root.submit(request.text); request.text = ""; }
                    }
                }
            }
        }
    }
}
