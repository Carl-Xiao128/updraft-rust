//! The panel, drawn with Slint.

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, ComboBox, Switch, ListView, Palette } from "std-widgets.slint";

    export struct Row { kind: string, a: string, b: string, bad: bool, warn: bool }

    export global Lang {
        in-out property <bool> zh;
    }

    component Pill inherits Rectangle {
        in property <string> label;
        in property <color> tone: #39d0b8;
        callback clicked();
        width: words.preferred-width + 24px;
        height: 28px;
        border-radius: 14px;
        border-width: 1px;
        border-color: tone.with-alpha(0.7);
        background: tone.with-alpha(area.pressed ? 0.45 : area.has-hover ? 0.28 : 0.14);
        words := Text { text: root.label; color: #f2f3f5; font-size: 13px; font-weight: 700; }
        area := TouchArea { mouse-cursor: pointer; clicked => { root.clicked(); } }
    }

    // The Live bar: a small strip that stays up while Live is on. It says what Live is doing and
    // carries Stop and Off.
    export component LiveBar inherits Window {
        title: "Updraft Live";
        no-frame: true;
        always-on-top: true;
        background: transparent;
        width: 520px;
        height: 46px;

        in property <string> phase: "connecting";
        in property <string> mode: "drive";
        // the talk key's name in hold-to-talk, else empty
        in property <string> hold-key;
        callback stop();
        callback off();

        property <color> tint: phase == "hearing" ? #ff5c7a : phase == "thinking" ? #7aa2ff : phase == "stopped" ? #ffb000
            : phase == "connecting" || (phase == "listening" && hold-key != "") ? #8f98ad : #39d0b8;
        property <string> word: phase == "connecting" ? (Lang.zh ? "连接中…" : "Connecting…") : phase == "hearing" ? (Lang.zh ? "正在听" : "Hearing you") : phase == "thinking" ? (Lang.zh ? "思考中" : "Thinking")
            : phase == "working" ? (Lang.zh ? "执行中" : "Working") : phase == "stopped" ? (Lang.zh ? "已停止：说话即可继续" : "Stopped: talk to go on")
            : hold-key != "" ? (Lang.zh ? "按住 " + hold-key + " 说话" : "Hold " + hold-key + " to talk") : (Lang.zh ? "正在聆听：直接说话" : "Listening: just talk");
        property <float> beat: phase == "stopped" ? 0 : abs(sin(360deg * mod(animation-tick(), 1400ms) / 1400ms / 2));

        Rectangle {
            x: (parent.width - self.width) / 2;
            width: row.preferred-width + 28px;
            height: parent.height;
            border-radius: 23px;
            border-width: 1px;
            border-color: root.tint.with-alpha(0.55);
            background: @linear-gradient(180deg, #1b1e2bf2 0%, #0e1016f2 100%);

            row := HorizontalLayout {
                x: 14px;
                width: self.preferred-width;
                spacing: 10px;
                alignment: start;
                Rectangle {
                    width: 14px;
                    Rectangle {
                        width: 10px + 3.5px * root.beat;
                        height: self.width;
                        border-radius: self.width / 2;
                        background: root.tint;
                    }
                }
                Text { text: "Live"; color: #eef0f5; font-size: 14px; font-weight: 700; vertical-alignment: center; }
                Text { text: root.word; color: root.tint; font-size: 14px; vertical-alignment: center; }
                VerticalLayout {
                    alignment: center;
                    Rectangle {
                        width: chip.preferred-width + 14px;
                        height: 20px;
                        border-radius: 10px;
                        border-width: 1px;
                        border-color: #4a5268;
                        chip := Text { text: root.mode; color: #aab2c5; font-size: 10px; font-weight: 700; }
                    }
                }
                VerticalLayout { alignment: center; Pill { label: "■ Stop"; tone: #ffb000; clicked => { root.stop(); } } }
                VerticalLayout { alignment: center; Pill { label: "Off"; tone: #8f98ad; clicked => { root.off(); } } }
            }
        }
    }

    export struct Ink { kind: string, x: length, y: length, w: length, h: length, label: string, path: string }

    // What the agent draws on the screen: where it is acting, and in guide mode points, boxes and
    // arrows. One see-through window over the whole screen that lets every click through.
    export component Overlay inherits Window {
        title: "Updraft overlay";
        no-frame: true;
        always-on-top: true;
        background: transparent;

        in property <[Ink]> inks;
        in property <bool> dot-on;
        in property <length> dot-x;
        in property <length> dot-y;
        in property <string> dot-label;
        in property <string> said;
        // "" | hear | work | good | bad: a soft light along the screen's edges
        in property <string> glow;
        // "" | thinking | working | paused | error | done, and what it is about: the capsule
        in property <string> capsule;
        in property <string> capsule-text;
        property <float> beat: abs(sin(360deg * mod(animation-tick(), 1200ms) / 1200ms / 2));
        property <float> glow-strength: root.glow == "" ? 0 : 0.45 + 0.4 * abs(sin(360deg * mod(animation-tick(), 2400ms) / 2400ms / 2));
        property <length> glow-size: 26px;
        property <color> g0: root.glow == "hear" ? #ff465a : root.glow == "good" ? #52dc6e : root.glow == "bad" ? #ff4646 : #39d0b8;
        property <color> g1: root.glow == "hear" ? #ff7ab6 : root.glow == "good" ? #39d0b8 : root.glow == "bad" ? #ff8c3c : #7aa2ff;
        property <color> g2: root.glow == "hear" ? #ff965a : root.glow == "good" ? #52dc6e : root.glow == "bad" ? #ff4646 : #b37feb;
        property <color> g3: root.glow == "hear" ? #ff7ab6 : root.glow == "good" ? #39d0b8 : root.glow == "bad" ? #ff8c3c : #ff7ab6;

        if root.glow != "": Rectangle {
            Rectangle { x: 0; y: 0; width: parent.width; height: root.glow-size; opacity: root.glow-strength;
                background: @linear-gradient(180deg, root.g0 0%, transparent 100%); }
            Rectangle { x: parent.width - root.glow-size; y: 0; width: root.glow-size; height: parent.height; opacity: root.glow-strength;
                background: @linear-gradient(270deg, root.g1 0%, transparent 100%); }
            Rectangle { x: 0; y: parent.height - root.glow-size; width: parent.width; height: root.glow-size; opacity: root.glow-strength;
                background: @linear-gradient(0deg, root.g2 0%, transparent 100%); }
            Rectangle { x: 0; y: 0; width: root.glow-size; height: parent.height; opacity: root.glow-strength;
                background: @linear-gradient(90deg, root.g3 0%, transparent 100%); }
        }

        if root.capsule != "": Rectangle {
            property <color> tint: root.capsule == "thinking" ? #7aa2ff : root.capsule == "working" ? #39d0b8 : root.capsule == "paused" ? #ffb000
                : root.capsule == "error" ? #ff5c5c : root.capsule == "done" ? #52c41a : #8f98ad;
            property <string> word: root.capsule == "thinking" ? (Lang.zh ? "思考中" : "Thinking") : root.capsule == "working" ? (Lang.zh ? "执行中" : "Working")
                : root.capsule == "paused" ? (Lang.zh ? "等待你" : "Waiting for you") : root.capsule == "error" ? (Lang.zh ? "出错了" : "Problem")
                : root.capsule == "done" ? (Lang.zh ? "完成" : "Done") : "";
            x: (parent.width - self.width) / 2;
            y: parent.height - 140px;
            width: min(parent.width - 300px, 96px + word-text.preferred-width + (root.capsule-text == "" ? 0px : 30px + min(detail.preferred-width, parent.width - 520px)) + 28px);
            height: 76px;
            border-radius: 26px;
            border-width: 1px;
            border-color: tint.with-alpha(0.38);
            background: @linear-gradient(180deg, #181b27f2 0%, #0c0e14f2 100%);
            // orb
            Rectangle { x: 18px; y: (parent.height - 44px) / 2; width: 44px; height: 44px; border-radius: 22px; border-width: 2px; border-color: tint.with-alpha(0.4); }
            Rectangle {
                property <length> size: root.capsule == "thinking" || root.capsule == "working" ? 22px + 6px * root.beat : 26px;
                x: 40px - self.size / 2; y: parent.height / 2 - self.size / 2; width: self.size; height: self.size; border-radius: self.size / 2;
                background: tint;
                Text { text: root.capsule == "done" ? "✓" : root.capsule == "error" ? "×" : root.capsule == "paused" ? "!" : ""; color: #0e1016; font-size: 15px; font-weight: 700; }
            }
            word-text := Text { x: 78px; height: parent.height; vertical-alignment: center; text: parent.word; color: tint; font-size: 16px; font-weight: 700; }
            if root.capsule-text != "": Rectangle { x: 78px + word-text.preferred-width + 14px; y: (parent.height - 18px) / 2; width: 1px; height: 18px; background: #2f3650; }
            detail := Text {
                x: 78px + word-text.preferred-width + 29px; height: parent.height; width: parent.width - self.x - 24px;
                vertical-alignment: center; text: root.capsule-text; color: #eef0f5; font-size: 16px; overflow: elide;
            }
        }

        for ink in root.inks: Rectangle {
            if ink.kind == "box": Rectangle {
                x: ink.x; y: ink.y; width: ink.w; height: ink.h;
                border-radius: 6px;
                border-width: 3px;
                border-color: #ffb000;
                background: #ffb00018;
            }
            if ink.kind == "point": Rectangle {
                x: ink.x - 16px; y: ink.y - 16px; width: 32px; height: 32px;
                border-radius: 16px;
                border-width: 3px;
                border-color: #ffb000;
                background: #ffb00030;
            }
            if ink.kind == "arrow": Path {
                x: 0; y: 0; width: root.width; height: root.height;
                viewbox-width: root.width / 1px;
                viewbox-height: root.height / 1px;
                commands: ink.path;
                stroke: #ffb000;
                stroke-width: 4px;
            }
            if ink.label != "": Rectangle {
                x: max(4px, min(root.width - self.width - 4px, ink.x + (ink.kind == "box" ? 0px : 22px)));
                y: max(4px, ink.y - (ink.kind == "box" ? 30px : 12px));
                width: words.preferred-width + 16px;
                height: 24px;
                border-radius: 12px;
                background: #14171cf0;
                border-width: 1px;
                border-color: #ffb000;
                words := Text { text: ink.label; color: #ffe2a0; font-size: 13px; font-weight: 600; }
            }
        }

        if root.dot-on: Rectangle {
            x: root.dot-x - self.width / 2;
            y: root.dot-y - self.height / 2;
            width: 22px + 10px * root.beat;
            height: self.width;
            border-radius: self.width / 2;
            border-width: 2px;
            border-color: #39d0b8;
            background: #39d0b840;
        }
        if root.dot-on && root.dot-label != "": Rectangle {
            x: max(4px, min(root.width - self.width - 4px, root.dot-x + 20px));
            y: max(4px, root.dot-y + 14px);
            width: min(360px, where.preferred-width + 16px);
            height: 22px;
            border-radius: 11px;
            background: #14171ce6;
            where := Text { width: parent.width - 16px; text: root.dot-label; color: #c9f5ec; font-size: 12px; overflow: elide; }
        }

        if root.said != "": Rectangle {
            x: (root.width - self.width) / 2;
            y: root.height - self.height - 90px;
            width: min(720px, root.width - 80px);
            height: speech.preferred-height + 24px;
            border-radius: 14px;
            background: #14171cf2;
            border-width: 1px;
            border-color: #7aa2ff88;
            speech := Text { x: 16px; width: parent.width - 32px; text: root.said; color: #eef1f5; font-size: 15px; wrap: word-wrap; }
        }
    }

    export struct Act { cmd: string, out: string, bad: bool, warn: bool }
    // One request in the history. `head`: it is the first one shown of its session.
    export struct Record {
        head: bool, when: string, count: int, request: string, summary: string, ok: bool, mode: string,
        clock: string, stamp: string, seconds: string, steps: [Act], said: [string],
    }
    export struct Totals { sessions: int, requests: int, ok: int, steps: int, time: string, all: int }

    component Soft inherits Rectangle {
        in property <string> label;
        in property <color> ink: #eef0f5;
        callback clicked();
        width: words.preferred-width + 34px; height: 34px; border-radius: 10px;
        background: area.pressed ? #2b3144 : area.has-hover ? #232838 : #191d2a;
        border-width: 1px; border-color: area.has-hover ? ink.with-alpha(0.55) : #2c3246;
        words := Text { text: root.label; color: root.ink; font-size: 14px; }
        area := TouchArea { mouse-cursor: pointer; clicked => { root.clicked(); } }
    }
    component Chip inherits Rectangle {
        in property <string> label;
        in property <color> ink: #9aa3b5;
        width: words.preferred-width + 22px; height: 28px; border-radius: 8px;
        background: ink.with-alpha(0.10); border-width: 1px; border-color: ink.with-alpha(0.45);
        words := Text { text: root.label; color: root.ink; font-size: 13px; font-weight: 700; }
    }
    component Stat inherits Rectangle {
        in property <string> label;
        in property <string> value;
        in property <color> ink;
        width: 176px; height: 86px; border-radius: 14px;
        background: area.has-hover ? #1d2232 : #171b28;
        border-width: 1px; border-color: area.has-hover ? ink.with-alpha(0.5) : #262c3e;
        Rectangle { x: 16px; y: 17px; width: 3px; height: 14px; border-radius: 1.5px; background: root.ink; }
        Text { x: 28px; y: 14px; text: root.label; color: #9aa3b5; font-size: 13px; }
        Text { x: 16px; y: 40px; text: root.value; color: root.ink; font-size: 26px; font-weight: 700; }
        area := TouchArea {}
    }

    // The history: totals on top, every request on the left (newest first, by session), and the
    // chosen one in full on the right.
    export component History inherits Window {
        title: Lang.zh ? "Updraft 历史记录" : "Updraft history";
        preferred-width: 1240px;
        preferred-height: 800px;
        min-width: 940px;
        min-height: 600px;
        background: #0e1016;
        default-font-family: "PingFang SC";
        in property <[Record]> records;
        in property <Totals> totals;
        in-out property <int> selected;
        in-out property <string> query;
        property <bool> asking;
        property <Record> sel: root.records[root.selected];
        property <bool> has-sel: root.selected >= 0 && root.selected < root.records.length;
        callback clear-all();
        callback search(string);
        callback refresh();
        callback closed();
        pure function tint(mode: string) -> color {
            return mode == "drive" ? #39d0b8 : mode == "guide" ? #b37feb : #9aa3b5;
        }

        init => { Palette.color-scheme = ColorScheme.dark; }

        FocusScope {
            key-pressed(event) => {
                if (event.text == Key.Escape) { if (root.asking) { root.asking = false; } else { root.closed(); } return accept; }
                if (event.text == Key.UpArrow) { root.selected = max(0, root.selected - 1); return accept; }
                if (event.text == Key.DownArrow) { root.selected = min(root.records.length - 1, root.selected + 1); return accept; }
                return reject;
            }
        }

        // ---- header
        head := Rectangle {
            x: 0; y: 0; width: parent.width; height: 196px; clip: true;
            background: @linear-gradient(180deg, #161b2b 0%, #0e1016 100%);
            Rectangle { x: 120px + 400px * abs(sin(360deg * mod(animation-tick(), 18000ms) / 18000ms / 2)); y: -170px; width: 620px; height: 300px; border-radius: 150px; opacity: 0.20; background: #39d0b8; }
            Rectangle { x: parent.width - 560px; y: -170px; width: 520px; height: 260px; border-radius: 130px; opacity: 0.16; background: #7aa2ff; }
            Rectangle {
                x: -parent.width * (1 - mod(animation-tick(), 6000ms) / 6000ms); y: 0; width: parent.width * 2; height: 3px;
                background: @linear-gradient(90deg, #39d0b8 0%, #7aa2ff 12.5%, #b37feb 25%, #ff7ab6 37.5%, #39d0b8 50%, #7aa2ff 62.5%, #b37feb 75%, #ff7ab6 87.5%, #39d0b8 100%);
            }
            Text { x: 28px; y: 22px; text: Lang.zh ? "历史记录" : "History"; color: #eef0f5; font-size: 27px; font-weight: 700; }
            Text { x: Lang.zh ? 150px : 136px; y: 38px; text: "U P D R A F T"; color: #7d8597; font-size: 12px; font-weight: 700; }
            HorizontalLayout {
                x: parent.width - self.preferred-width - 28px; y: 24px; width: self.preferred-width; height: 34px;
                spacing: 10px;
                LineEdit {
                    width: 300px;
                    placeholder-text: Lang.zh ? "搜索" : "Search";
                    text <=> root.query;
                    edited(text) => { root.search(text); }
                }
                Soft { label: Lang.zh ? "刷新" : "Refresh"; clicked => { root.refresh(); } }
                Soft { label: Lang.zh ? "清空历史" : "Clear history"; ink: #ff9c9c; clicked => { root.asking = true; } }
            }
            HorizontalLayout {
                x: 28px; y: 86px; width: self.preferred-width; height: 86px;
                spacing: 14px;
                Stat { label: Lang.zh ? "会话" : "Sessions"; value: root.totals.sessions; ink: #7aa2ff; }
                Stat { label: Lang.zh ? "请求" : "Requests"; value: root.totals.requests; ink: #eef0f5; }
                Stat { label: Lang.zh ? "成功率" : "Success";
                       value: root.totals.requests == 0 ? "–" : round(100 * root.totals.ok / root.totals.requests) + "%";
                       ink: root.totals.requests > 0 && root.totals.ok == root.totals.requests ? #52c41a : #ffd666; }
                Stat { label: Lang.zh ? "操作步数" : "Actions"; value: root.totals.steps; ink: #39d0b8; }
                Stat { label: Lang.zh ? "总用时" : "Total time"; value: root.totals.time; ink: #b37feb; }
            }
            if root.query != "": Text {
                x: parent.width - self.preferred-width - 28px; y: 150px; color: #ffd666; font-size: 13px;
                text: Lang.zh ? "已筛选：" + root.records.length + " / " + root.totals.all + " 条" : "Filtered: " + root.records.length + " of " + root.totals.all;
            }
            Rectangle { x: 0; y: parent.height - 1px; width: parent.width; height: 1px; background: #222737; }
        }

        // ---- list of requests
        Rectangle { x: 0; y: 196px; width: 470px; height: parent.height - 196px; background: #11141d; }
        Rectangle { x: 470px; y: 196px; width: 1px; height: parent.height - 196px; background: #222737; }
        if root.records.length == 0: Text {
            x: 0; y: 286px; width: 470px; horizontal-alignment: center; color: #7d8597; font-size: 15px;
            text: root.query == "" ? (Lang.zh ? "没有记录" : "No history yet") : (Lang.zh ? "没有匹配的记录" : "Nothing matches");
        }
        ListView {
            x: 0; y: 202px; width: 470px; height: parent.height - 208px;
            for record[index] in root.records: Rectangle {
                property <bool> chosen: index == root.selected;
                height: (record.head ? 40px : 0px) + 76px;
                if record.head: Text { x: 24px; y: 16px; text: (Lang.zh ? "会话  " : "Session  ") + record.when; color: #9aa3b5; font-size: 12px; font-weight: 700; }
                if record.head: Text { x: parent.width - self.preferred-width - 24px; y: 16px; color: #7d8597; font-size: 12px;
                                       text: Lang.zh ? record.count + " 条" : record.count + " requests"; }
                Rectangle {
                    x: 14px; y: (record.head ? 40px : 0px) + 4px; width: parent.width - 28px; height: 68px; border-radius: 12px;
                    background: chosen ? #232a40 : pick.has-hover ? #1b2030 : #161a26;
                    border-width: 1px; border-color: chosen ? #5570c8 : pick.has-hover ? #333b55 : #202536;
                    Rectangle { x: 0; y: (parent.height - self.height) / 2; width: 3px; height: chosen ? 36px : 0px; border-radius: 1.5px; background: #7aa2ff;
                                animate height { duration: 180ms; easing: ease-out; } }
                    Rectangle { x: 16px; y: 16px; width: 10px; height: 10px; border-radius: 5px; background: record.ok ? #52c41a : #ff5c5c; }
                    Text { x: 36px; y: 10px; width: parent.width - 52px; text: record.request; overflow: elide; color: #eef0f5; font-size: 15px; font-weight: 700; }
                    Text { x: 36px; y: 40px; text: record.clock; color: #7d8597; font-family: "Menlo"; font-size: 12px; }
                    Text { x: 104px; y: 41px; text: record.mode; color: root.tint(record.mode); font-size: 11px; font-weight: 700; }
                    Text { x: parent.width - self.preferred-width - 16px; y: 40px; color: #7d8597; font-size: 12px;
                           text: Lang.zh ? record.steps.length + " 步  ·  " + record.seconds + " 秒" : record.steps.length + " steps  ·  " + record.seconds + " s"; }
                    pick := TouchArea { clicked => { root.selected = index; } }
                }
            }
        }

        // ---- one request in full
        if !root.has-sel: Text {
            x: 511px; y: 256px; width: parent.width - 551px; wrap: word-wrap; color: #7d8597; font-size: 15px;
            text: Lang.zh ? "直接说话（Live），或按住说话键、按 F9 输入，记录会出现在这里。" : "Just talk (Live), hold the talk key, or press F9 to type. Your requests will show up here.";
        }
        if root.has-sel: Flickable {
            x: 471px; y: 196px; width: parent.width - 471px; height: parent.height - 196px;
            content-height: body.preferred-height + 60px;
            body := VerticalLayout {
                x: 40px; y: 30px; width: parent.width - 80px; height: self.preferred-height;
                spacing: 0;
                HorizontalLayout {
                    spacing: 8px;
                    alignment: start;
                    Chip { label: root.sel.ok ? (Lang.zh ? "✓ 完成" : "✓ Done") : (Lang.zh ? "× 未完成" : "× Not finished"); ink: root.sel.ok ? #52c41a : #ff5c5c; }
                    if root.sel.mode != "": Chip { label: root.sel.mode; ink: root.tint(root.sel.mode); }
                    Chip { label: root.sel.stamp; }
                    Chip { label: root.sel.seconds + (Lang.zh ? " 秒" : " s"); }
                }
                Rectangle { height: 18px; }
                Text { text: root.sel.request; wrap: word-wrap; color: #eef0f5; font-size: 22px; font-weight: 700; }
                Rectangle { height: 22px; }
                if root.sel.steps.length > 0: Text {
                    height: self.preferred-height + 12px; vertical-alignment: top;
                    text: Lang.zh ? "操作  ·  " + root.sel.steps.length + " 步" : "Actions  ·  " + root.sel.steps.length;
                    color: #9aa3b5; font-size: 12px; font-weight: 700;
                }
                for act in root.sel.steps: Rectangle {
                    property <color> ink: act.bad ? #ff5c5c : act.warn ? #ffb000 : #39d0b8;
                    height: lines.preferred-height + 28px;
                    Rectangle { x: 6.5px; y: 0; width: 1px; height: parent.height; background: #2a2e3a; }
                    Rectangle { x: 3px; y: 16px; width: 8px; height: 8px; border-radius: 4px; background: parent.ink; }
                    Rectangle {
                        x: 30px; y: 0; width: parent.width - 30px; height: parent.height - 8px; border-radius: 10px;
                        background: #151925; border-width: 1px; border-color: #212638;
                    }
                    lines := VerticalLayout {
                        x: 44px; y: 10px; width: parent.width - 58px; height: self.preferred-height;
                        spacing: 4px;
                        Text { text: act.cmd; wrap: char-wrap; color: #dbe1ee; font-family: "Menlo"; font-size: 14px; }
                        if act.out != "": Text {
                            wrap: word-wrap; font-size: 13px;
                            text: (act.bad ? "× " : act.warn ? "○ " : "✓ ") + act.out;
                            color: act.bad ? #ff8a8a : act.warn ? #ffc552 : #7d8597;
                        }
                    }
                }
                for line in root.sel.said: Rectangle {
                    height: words.preferred-height + 26px;
                    Rectangle { x: 6.5px; y: 0; width: 1px; height: parent.height; background: #2a2e3a; }
                    Rectangle { x: 1.5px; y: 13px; width: 11px; height: 11px; border-radius: 5.5px; background: #ffd666; }
                    words := Text { x: 30px; y: 8px; width: parent.width - 30px; text: line; wrap: word-wrap; color: #ffe9a8; font-size: 16px; }
                }
                Rectangle {
                    property <color> ink: root.sel.ok ? #52c41a : #ff5c5c;
                    height: end.preferred-height + 20px;
                    Rectangle { x: 6.5px; y: 0; width: 1px; height: 18px; background: #2a2e3a; }
                    Rectangle { x: 1px; y: 12px; width: 12px; height: 12px; border-radius: 6px; background: parent.ink; }
                    end := VerticalLayout {
                        x: 30px; y: 6px; width: parent.width - 30px; height: self.preferred-height;
                        spacing: 4px;
                        Text { text: root.sel.ok ? (Lang.zh ? "完成" : "Done") : (Lang.zh ? "未完成" : "Not finished"); color: root.sel.ok ? #52c41a : #ff5c5c; font-size: 16px; font-weight: 700; }
                        Text { text: root.sel.summary; wrap: word-wrap; color: #b9c1d2; font-size: 14px; }
                    }
                }
            }
        }

        // ---- clear everything?
        if root.asking: Rectangle {
            background: #080a10b0;
            TouchArea { clicked => { root.asking = false; } }
            Rectangle {
                width: 460px; height: 190px; border-radius: 18px; background: #181c29; border-width: 1px; border-color: #5a3340;
                TouchArea {}
                Text { x: 28px; y: 26px; text: Lang.zh ? "清空历史" : "Clear history"; color: #ff9c9c; font-size: 18px; font-weight: 700; }
                Text { x: 28px; y: 64px; width: parent.width - 56px; wrap: word-wrap; color: #dfe4ee; font-size: 15px;
                       text: Lang.zh ? "删除本机保存的全部历史记录？此操作无法撤销。" : "Delete all history saved on this computer? This cannot be undone."; }
                HorizontalLayout {
                    x: parent.width - self.preferred-width - 28px; y: parent.height - 58px; width: self.preferred-width; height: 34px;
                    spacing: 10px;
                    Soft { label: Lang.zh ? "取消" : "Cancel"; clicked => { root.asking = false; } }
                    Soft { label: Lang.zh ? "全部删除" : "Delete all"; ink: #ff9c9c; clicked => { root.asking = false; root.clear-all(); } }
                }
            }
        }
    }

    export struct Permission { name: string, what: string, ok: bool }

    export struct Planner { spec: string, label: string, ok: bool }

    component Tile inherits Rectangle {
        in property <string> name;
        in property <string> about;
        in property <bool> picked;
        in property <bool> keyed;
        callback clicked();
        height: 104px;
        horizontal-stretch: 1;
        border-radius: 14px;
        border-width: picked ? 2px : 1px;
        border-color: picked ? #39d0b8 : #30364a;
        background: picked ? #1d2a33 : area.has-hover ? #1c2030 : #161a26;
        Text { x: 14px; y: 12px; text: root.name; color: #f2f3f5; font-size: 16px; font-weight: 700; }
        Text { x: parent.width - self.width - 14px; y: 14px; font-size: 12px;
               text: root.keyed ? (Lang.zh ? "✓ 已有密钥" : "✓ key saved") : (Lang.zh ? "还没有密钥" : "no key yet");
               color: root.keyed ? #52c41a : #7d8597; }
        Text { x: 14px; y: 40px; width: parent.width - 28px; wrap: word-wrap; text: root.about; color: #aab2c5; font-size: 12px; }
        area := TouchArea { mouse-cursor: pointer; clicked => { root.clicked(); } }
    }

    // Setup: which Live service, its key, the permissions the system wants, and the planner.
    export component Setup inherits Window {
        title: "Updraft setup";
        no-frame: true;
        always-on-top: true;
        background: transparent;
        width: 610px;
        default-font-family: "PingFang SC";
        // "openai" | "gemini"
        in property <string> service: "openai";
        in property <bool> key-openai;
        in property <bool> key-gemini;
        in property <string> note;
        in property <bool> note-bad;
        in property <bool> checking;
        // "" when the chosen planner cannot be used yet
        in property <string> planner;
        in property <string> planner-spec: "auto";
        in property <[Planner]> planners;
        in property <[Permission]> permissions;
        in property <bool> permissions-ok;
        in property <bool> can-restart;
        in-out property <string> live-model;
        property <bool> advanced;
        property <bool> has-key: root.service == "gemini" ? root.key-gemini : root.key-openai;
        callback pick-service(string);
        callback save-key(string);
        callback open-settings(string);
        callback check-again();
        callback restart();
        callback pick-planner(string);
        callback done(string);
        callback closed();
        callback drag(length, length);

        init => { Palette.color-scheme = ColorScheme.dark; }

        Rectangle {
            border-radius: 20px;
            border-width: 1px;
            border-color: #39d0b855;
            background: #11131b;
            FocusScope {
                key-pressed(event) => {
                    if (event.text == Key.Escape) { root.closed(); return accept; }
                    return reject;
                }
                VerticalLayout {
                    padding: 26px;
                    spacing: 12px;

                    // title; hold it to move the window
                    Rectangle {
                        height: 30px;
                        TouchArea {
                            moved => { if (self.pressed) { root.drag(self.mouse-x - self.pressed-x, self.mouse-y - self.pressed-y); } }
                        }
                        Text { x: 0; height: parent.height; vertical-alignment: center; text: Lang.zh ? "设置 Updraft" : "Set up Updraft"; color: #f2f3f5; font-size: 19px; font-weight: 700; }
                        Rectangle {
                            x: parent.width - 28px; y: 1px; width: 28px; height: 28px; border-radius: 14px;
                            background: shut.has-hover ? #3a4158 : #232838;
                            Text { text: "×"; color: #c9d0e0; font-size: 17px; }
                            shut := TouchArea { mouse-cursor: pointer; clicked => { root.closed(); } }
                        }
                    }
                    Text { wrap: word-wrap; color: #aab2c5; font-size: 13px;
                           text: Lang.zh ? "Live 模式会一直听你说话并操作电脑。它需要一个服务的密钥，以及系统的几项权限。"
                                         : "Live listens to you and works the computer. It needs a key for one service and a few permissions from the system."; }

                    // ---- 1: the service
                    Text { text: Lang.zh ? "1 · 选择服务" : "1 · Choose a service"; color: #7aa2ff; font-size: 13px; font-weight: 700; }
                    HorizontalLayout {
                        spacing: 12px;
                        Tile {
                            name: "OpenAI"; picked: root.service != "gemini"; keyed: root.key-openai;
                            about: Lang.zh ? "中英混说听得更准，能忽略不是对它说的话。按用量付费。" : "Hears mixed Chinese and English better and can ignore talk not meant for it. Paid per use.";
                            clicked => { root.pick-service("openai"); }
                        }
                        Tile {
                            name: "Google"; picked: root.service == "gemini"; keyed: root.key-gemini;
                            about: Lang.zh ? "有免费额度。无法判断你是不是在对它说话。" : "Has a free tier. Cannot tell whether you are talking to it.";
                            clicked => { root.pick-service("gemini"); }
                        }
                    }
                    HorizontalLayout {
                        spacing: 10px;
                        key := LineEdit {
                            input-type: password; // a key is never shown on screen
                            enabled: !root.checking;
                            placeholder-text: root.has-key ? (Lang.zh ? "粘贴新密钥可替换现有的" : "Paste a new key to replace the saved one") : (Lang.zh ? "把密钥粘贴到这里" : "Paste the key here");
                            accepted(text) => { if (text != "") { root.save-key(text); self.text = ""; } }
                        }
                        VerticalLayout {
                            alignment: center;
                            Pill {
                                label: root.checking ? (Lang.zh ? "检查中…" : "Checking…") : (Lang.zh ? "保存密钥" : "Save key");
                                tone: #7aa2ff; opacity: root.checking || key.text == "" ? 0.5 : 1;
                                clicked => { if (!root.checking && key.text != "") { root.save-key(key.text); key.text = ""; } }
                            }
                        }
                    }
                    Text { wrap: word-wrap; color: #7d8597; font-size: 12px;
                           text: root.service == "gemini"
                               ? (Lang.zh ? "在 aistudio.google.com 的 “Get API key” 里创建。密钥先向服务确认，再保存在这台电脑上 Updraft 自己的文件里，只有你能读取。"
                                          : "Create one at aistudio.google.com under “Get API key”. It is checked with the service, then kept in Updraft's own file on this computer, readable only by you.")
                               : (Lang.zh ? "在 platform.openai.com 的 “API keys” 里创建。密钥先向服务确认，再保存在这台电脑上 Updraft 自己的文件里，只有你能读取。"
                                          : "Create one at platform.openai.com under “API keys”. It is checked with the service, then kept in Updraft's own file on this computer, readable only by you."); }
                    if root.note != "": Text { wrap: word-wrap; text: root.note; color: root.note-bad ? #ff5c5c : #52c41a; font-size: 13px; }

                    // ---- 2: permissions
                    if root.permissions.length > 0: Text { text: Lang.zh ? "2 · 系统权限" : "2 · Permissions"; color: #7aa2ff; font-size: 13px; font-weight: 700; }
                    for permission in root.permissions: HorizontalLayout {
                        spacing: 10px;
                        Text { text: permission.ok ? "✓" : "×"; color: permission.ok ? #52c41a : #ff5c5c; font-size: 15px; font-weight: 700; width: 18px; vertical-alignment: center; }
                        VerticalLayout {
                            horizontal-stretch: 1;
                            alignment: center;
                            Text { text: permission.name; color: #eef0f5; font-size: 14px; }
                            Text { text: permission.what; color: #7d8597; font-size: 11px; overflow: elide; }
                        }
                        if !permission.ok: VerticalLayout {
                            alignment: center;
                            Pill { label: Lang.zh ? "打开设置" : "Open settings"; tone: #7aa2ff; clicked => { root.open-settings(permission.name); } }
                        }
                    }
                    if root.permissions.length > 0 && !root.permissions-ok: HorizontalLayout {
                        spacing: 10px;
                        alignment: start;
                        Pill { label: Lang.zh ? "重新检查" : "Check again"; tone: #7aa2ff; clicked => { root.check-again(); } }
                        if root.can-restart: Pill { label: Lang.zh ? "重启 Updraft" : "Restart Updraft"; tone: #7aa2ff; clicked => { root.restart(); } }
                        Text { vertical-alignment: center; color: #7d8597; font-size: 12px; text: Lang.zh ? "打开开关后需要重启 Updraft 才生效" : "After turning one on, Updraft has to start again"; }
                    }

                    // ---- the planner, and the model name for those who want it
                    Text { wrap: word-wrap; color: #7d8597; font-size: 12px;
                           text: root.planner != "" ? (Lang.zh ? "较长的任务交给：" : "Longer jobs go to: ") + root.planner
                               : (Lang.zh ? "可选：较长的任务要有一个规划模型。Claude：安装 Claude Code 后运行 claude 并登录，不需要密钥。OpenAI：用上面的 OpenAI 密钥。"
                                          : "Optional: longer jobs need a planner. Claude: install Claude Code, run `claude` and sign in; no key needed. OpenAI: uses the OpenAI key above."); }
                    HorizontalLayout {
                        spacing: 8px;
                        alignment: start;
                        for choice in root.planners: Rectangle {
                            property <bool> chosen: choice.spec == root.planner-spec;
                            width: chip.preferred-width + 26px; height: 30px; border-radius: 15px;
                            border-width: 1px; border-color: chosen ? #3fd9b6 : #2a3042;
                            background: chosen ? #16302c : #161a26;
                            opacity: choice.ok ? 1 : 0.55;
                            chip := Text { text: choice.label + (choice.ok ? "" : (Lang.zh ? "（未就绪）" : " (not ready)")); color: chosen ? #e8edf7 : #aab2c5; font-size: 12px; }
                            TouchArea { mouse-cursor: pointer; clicked => { root.pick-planner(choice.spec); } }
                        }
                    }
                    Rectangle {
                        height: 18px;
                        Text { x: 0; text: (root.advanced ? "▾ " : "▸ ") + (Lang.zh ? "高级" : "Advanced"); color: #8a93a8; font-size: 12px; }
                        TouchArea { x: 0; width: 110px; mouse-cursor: pointer; clicked => { root.advanced = !root.advanced; } }
                    }
                    if root.advanced: HorizontalLayout {
                        spacing: 10px;
                        alignment: start;
                        Text { vertical-alignment: center; text: Lang.zh ? "Live 模型" : "Live model"; color: #aab2c5; font-size: 13px; }
                        LineEdit {
                            width: 300px;
                            text <=> root.live-model;
                            placeholder-text: Lang.zh ? "留空 = 该服务的默认模型" : "blank = the service's default";
                        }
                    }

                    HorizontalLayout {
                        spacing: 10px;
                        Text { horizontal-stretch: 1; vertical-alignment: center; color: #7d8597; font-size: 12px;
                               text: root.has-key ? "" : (Lang.zh ? "先为选中的服务保存一个密钥" : "Save a key for the chosen service first"); }
                        VerticalLayout {
                            alignment: center;
                            Pill {
                                label: Lang.zh ? "完成并开启 Live" : "Finish and turn Live on";
                                tone: #39d0b8; opacity: root.has-key ? 1 : 0.4;
                                clicked => { if (root.has-key) { root.done(root.live-model); } }
                            }
                        }
                    }
                }
            }
        }
    }

    // The menu bar item: what the app is when no window is open.
    export component Tray inherits SystemTrayIcon {
        icon: @image-url("../assets/tray.png");
        tooltip: "Updraft";

        in property <string> planner-name;
        in property <string> planner: "auto";
        in property <string> mode: "drive";
        in property <string> listen: "always";
        in property <string> service: "openai";
        in property <bool> speak;
        in property <bool> at-login;
        callback toggle-at-login();
        callback pick-language(string);
        callback ask();
        in property <string> ask-key: "F9";
        callback pick-service(string);
        callback toggle-speak();
        in property <string> talk-key: "right option";
        in property <bool> live-on;
        callback show-panel();
        callback toggle-live();
        callback show-history();
        callback show-setup();
        callback new-session();
        callback pick-planner(string);
        callback pick-listen(string);
        callback pick-mode(string);
        callback stop();
        callback quit();

        // The system's check marks. A click flips the mark by itself, so they are set again from
        // the settings a few times a second.
        in-out property <bool> c0;
        in-out property <bool> c1;
        in-out property <bool> c2;
        in-out property <bool> c3;
        in-out property <bool> c4;
        in-out property <bool> c5;
        in-out property <bool> c6;
        in-out property <bool> c7;
        in-out property <bool> c8;
        in-out property <bool> c9;
        in-out property <bool> c10;
        in-out property <bool> c11;
        in-out property <bool> c12;
        in-out property <bool> c13;
        in-out property <bool> c14;
        function sync() {
            root.c0 = root.live-on;
            root.c1 = root.service != "gemini";
            root.c2 = root.service == "gemini";
            root.c3 = root.speak;
            root.c4 = root.listen == "always";
            root.c5 = root.listen == "hold";
            root.c6 = root.planner == "auto" || root.planner == "";
            root.c7 = root.planner == "claude-cli:opus";
            root.c8 = root.planner == "openai:gpt-6.3-astra";
            root.c9 = root.mode == "drive";
            root.c10 = root.mode == "guide";
            root.c11 = root.mode == "dry-run";
            root.c12 = !Lang.zh;
            root.c13 = Lang.zh;
            root.c14 = root.at-login;
        }
        Timer { interval: 250ms; running: true; triggered => { root.sync(); } }
        Menu {
            MenuItem { title: (Lang.zh ? "输入请求…" : "Ask…") + "  (" + root.ask-key + ")"; activated => { root.ask(); } }
            MenuItem { title: (Lang.zh ? "显示上一次的记录" : "Show the last request"); activated => { root.show-panel(); } }
            MenuItem { title: (Lang.zh ? "模型：" : "Model: ") + root.planner-name; enabled: false; }
            MenuItem { title: "Live"; checkable: true; checked <=> root.c0; activated => { root.toggle-live(); } }
            Menu {
                title: (Lang.zh ? "Live 服务" : "Live service");
                MenuItem { title: "OpenAI"; checkable: true; checked <=> root.c1; activated => { root.pick-service("openai"); } }
                MenuItem { title: "Google Gemini"; checkable: true; checked <=> root.c2; activated => { root.pick-service("gemini"); } }
            }
            MenuItem { title: (Lang.zh ? "朗读回复" : "Speak replies"); checkable: true; checked <=> root.c3; activated => { root.toggle-speak(); } }
            Menu {
                title: (Lang.zh ? "Live 聆听方式" : "Live listens");
                MenuItem { title: (Lang.zh ? "一直聆听" : "All the time"); checkable: true; checked <=> root.c4; activated => { root.pick-listen("always"); } }
                MenuItem { title: Lang.zh ? "按住 " + root.talk-key + " 时" : "While " + root.talk-key + " is held"; checkable: true; checked <=> root.c5; activated => { root.pick-listen("hold"); } }
            }
            Menu {
                title: (Lang.zh ? "较长任务交给" : "Longer jobs go to");
                MenuItem { title: (Lang.zh ? "自动" : "Automatic"); checkable: true; checked <=> root.c6; activated => { root.pick-planner("auto"); } }
                MenuItem { title: "Claude Opus (Claude Code)"; checkable: true; checked <=> root.c7; activated => { root.pick-planner("claude-cli:opus"); } }
                MenuItem { title: "OpenAI gpt-6.3-astra"; checkable: true; checked <=> root.c8; activated => { root.pick-planner("openai:gpt-6.3-astra"); } }
            }
            Menu {
                title: (Lang.zh ? "模式" : "Mode");
                MenuItem { title: (Lang.zh ? "代操作：直接做" : "Drive: do it"); checkable: true; checked <=> root.c9; activated => { root.pick-mode("drive"); } }
                MenuItem { title: (Lang.zh ? "引导：指给我看" : "Guide: show me"); checkable: true; checked <=> root.c10; activated => { root.pick-mode("guide"); } }
                MenuItem { title: (Lang.zh ? "演练：什么都不按" : "Dry run: press nothing"); checkable: true; checked <=> root.c11; activated => { root.pick-mode("dry-run"); } }
            }
            MenuItem { title: (Lang.zh ? "历史…" : "History…"); activated => { root.show-history(); } }
            MenuItem { title: (Lang.zh ? "设置（密钥与权限）…" : "Setup (key and permissions)…"); activated => { root.show-setup(); } }
            MenuItem { title: (Lang.zh ? "新会话（忘掉之前的请求）" : "New session (forget earlier requests)"); activated => { root.new-session(); } }
            Menu {
                title: "Language / 语言";
                MenuItem { title: "English"; checkable: true; checked <=> root.c12; activated => { root.pick-language("en"); } }
                MenuItem { title: "中文"; checkable: true; checked <=> root.c13; activated => { root.pick-language("zh"); } }
            }
            MenuItem { title: (Lang.zh ? "登录时启动" : "Start at login"); checkable: true; checked <=> root.c14; activated => { root.toggle-at-login(); } }
            MenuSeparator {}
            MenuItem { title: (Lang.zh ? "停止（按两次 Esc）" : "Stop  (Esc twice)"); activated => { root.stop(); } }
            MenuSeparator {}
            MenuItem { title: (Lang.zh ? "退出 Updraft" : "Quit Updraft"); activated => { root.quit(); } }
        }
    }

    component RowLine inherits Rectangle {
        in property <Row> item;
        in property <bool> first;
        in property <string> took;
        property <color> node: item.kind == "you" ? #7aa2ff : item.kind == "say" ? #ffd666 : item.kind == "result" ? (item.bad ? #ff5c5c : #52c41a)
            : item.kind == "note" ? (item.bad ? #ff5c5c : #5b6480) : item.bad ? #ff5c5c : item.warn ? #ffb000 : #39d0b8;
        property <length> r: item.kind == "step" || item.kind == "note" ? 3.5px : 5.5px;
        property <string> second: item.kind == "step" && item.b != "" ? (item.bad ? "× " : item.warn ? "○ " : "✓ ") + item.b : item.kind == "result" && item.bad ? item.a : "";
        height: inner.preferred-height + (item.kind == "step" ? 8px : 12px);
        // the rail and this line's node on it
        Rectangle { x: 29.5px; y: first ? 10px : 0; width: 1px; height: item.kind == "result" ? 10px : parent.height - self.y; background: #2a2e3a; }
        Rectangle { x: 30px - root.r; y: 9px - root.r; width: root.r * 2; height: root.r * 2; border-radius: root.r; background: root.node; }
        inner := VerticalLayout {
            x: 52px; y: 0; width: parent.width - 76px; height: self.preferred-height;
            spacing: 2px;
            Text {
                text: item.kind == "result" ? (item.bad ? (Lang.zh ? "× 未完成" : "× Not finished") : (Lang.zh ? "✓ 完成" : "✓ Done")) + "  ·  " + root.took + (Lang.zh ? " 秒" : " s") : item.a;
                wrap: word-wrap;
                color: item.kind == "you" ? #eef0f5 : item.kind == "say" ? #ffe9a8 : item.kind == "result" ? root.node : item.kind == "note" ? (item.bad ? #ff9c9c : #8a93a8) : #cfd6e4;
                font-family: item.kind == "step" ? "Menlo" : "";
                font-size: item.kind == "you" ? 16px : item.kind == "say" ? 15px : item.kind == "step" || item.kind == "note" ? 13px : 14px;
                font-weight: item.kind == "you" || item.kind == "result" ? 700 : 400;
            }
            if root.second != "": Text {
                text: root.second;
                wrap: word-wrap;
                color: item.kind == "step" ? (item.bad ? #ff5c5c : item.warn ? #ffb000 : #7d8597) : #7d8597;
                font-size: 12px;
            }
        }
    }

    // The record of the request in hand, at the right edge of the screen. It comes up when you
    // start talking or a request arrives and goes away a while after the request ends. It has
    // nothing to type into: it can be moved (hold it anywhere) and folded (the arrow, or a double click).
    export component Panel inherits Window {
        title: "Updraft";
        always-on-top: true;
        no-frame: true;
        background: transparent;
        default-font-family: "PingFang SC";

        in property <[Row]> rows;
        in property <bool> shown;
        in property <bool> hearing;
        in property <bool> ended;
        in property <string> mode;
        in property <int> hidden;
        in property <string> elapsed;
        in property <string> took;
        // the talk key is being held, so letting go ends the sentence
        in property <bool> held;
        in property <bool> busy;
        in property <length> most: 700px;
        in-out property <bool> folded;
        callback drag(length, length);
        callback wants-height(length);
        callback show-history();
        callback new-session();
        callback stop();
        out property <length> wanted: root.folded ? 62px : min(body.preferred-height + 76px, root.most);
        changed wanted => { root.wants-height(root.wanted); }
        property <float> beat: root.shown && !root.ended ? abs(sin(360deg * mod(animation-tick(), 1040ms) / 1040ms / 2)) : 1;
        property <duration> turn: root.shown && !root.ended ? mod(animation-tick(), 3200ms) : 0ms;

        init => { Palette.color-scheme = ColorScheme.dark; }

        Rectangle {
            opacity: root.shown ? 1 : 0;
            animate opacity { duration: 300ms; easing: ease-out; }
            border-radius: 20px;
            border-width: 1px;
            border-color: #a0b4ff33;
            background: @linear-gradient(180deg, #191c29f3 0%, #0c0e14f3 100%);
            clip: true;

            ContextMenuArea {
                Menu {
                    MenuItem { title: (Lang.zh ? "历史…" : "History…"); activated => { root.show-history(); } }
                    MenuItem { title: (Lang.zh ? "新会话" : "New session"); activated => { root.new-session(); } }
                    MenuSeparator {}
                    MenuItem { title: root.busy ? (Lang.zh ? "停止" : "Stop") : (Lang.zh ? "没有可停止的" : "Nothing to stop"); enabled: root.busy; activated => { root.stop(); } }
                }
                TouchArea {
                    mouse-cursor: self.pressed ? grabbing : grab;
                    moved => {
                        if (self.pressed) { root.drag(self.mouse-x - self.pressed-x, self.mouse-y - self.pressed-y); }
                    }
                    double-clicked => { root.folded = !root.folded; }
                }
            }

            // the moving accent strip, inset so it stays inside the rounded corners
            Rectangle {
                x: 20px; y: 0; width: parent.width - 40px; height: 3px; clip: true;
                Rectangle {
                    x: -parent.width * (1 - root.turn / 3200ms); width: parent.width * 2; height: 3px;
                    background: @linear-gradient(90deg, #39d0b8 0%, #7aa2ff 12.5%, #b37feb 25%, #ff7ab6 37.5%, #39d0b8 50%, #7aa2ff 62.5%, #b37feb 75%, #ff7ab6 87.5%, #39d0b8 100%);
                }
            }

            // header
            Rectangle {
                x: 0; y: 14px; width: parent.width; height: 34px;
                Rectangle {
                    x: 20px; y: 11px; width: 12px; height: 12px; border-radius: 6px;
                    background: root.hearing ? #ff5c7a : root.ended ? #5b6480 : #39d0b8;
                    opacity: 0.35 + 0.65 * root.beat;
                }
                Text { x: 42px; height: parent.height; vertical-alignment: center; text: "U P D R A F T"; color: #aab2c5; font-size: 12px; font-weight: 700; }
                if root.mode != "": Rectangle {
                    property <color> c: root.mode == "drive" ? #39d0b8 : root.mode == "guide" ? #b37feb : #9aa3b5;
                    x: 150px; y: 7px; width: mode-text.preferred-width + 16px; height: 20px; border-radius: 6px; border-width: 1px; border-color: self.c;
                    mode-text := Text { text: root.mode; color: parent.c; font-size: 11px; font-weight: 700; }
                }
                Text { x: parent.width - 50px - self.width; width: 80px; height: parent.height; horizontal-alignment: right; vertical-alignment: center;
                       text: root.elapsed; color: #7d8597; font-family: "Menlo"; font-size: 13px; }
                Rectangle {
                    x: parent.width - 42px; y: 5px; width: 28px; height: 24px; border-radius: 7px;
                    background: fold.has-hover ? #2a2e3a : transparent;
                    Text { text: root.folded ? "▸" : "▾"; color: #aab2c5; font-size: 15px; }
                    fold := TouchArea { mouse-cursor: pointer; clicked => { root.folded = !root.folded; } }
                }
            }
            Rectangle { x: 20px; y: 48px; width: parent.width - 40px; height: 1px; background: #2a2e3a; }

            body := VerticalLayout {
                x: 0; y: 61px; width: parent.width; height: self.preferred-height;
                spacing: 0;
                if root.hearing: Rectangle {
                    height: 34px;
                    Rectangle { x: 25px; y: 9px; width: 10px; height: 10px; border-radius: 5px; background: #ff5c7a; }
                    Text { x: 52px; y: 4px; color: #eef0f5; font-size: 15px;
                           text: root.held ? (Lang.zh ? "正在听…  松开按键结束" : "Listening…  let go of the key to finish")
                                           : (Lang.zh ? "正在听…  说完停一下就行" : "Listening…  just pause when you are done"); }
                }
                if root.hidden > 0: Rectangle {
                    height: 24px;
                    Text { x: 52px; y: 0; color: #7d8597; font-size: 12px; text: Lang.zh ? "… 前面还有 " + root.hidden + " 步" : "… " + root.hidden + " earlier steps"; }
                }
                for line[index] in root.rows: RowLine { item: line; first: index == 0; took: root.took; }
                if !root.ended && !root.hearing && root.rows.length > 0: Rectangle {
                    height: 28px;
                    Rectangle { x: 26.5px; y: 5px; width: 7px; height: 7px; border-radius: 3.5px; border-width: 1px; border-color: #7aa2ff; }
                    Text { x: 52px; y: 0; text: (Lang.zh ? "思考中" : "Thinking"); color: #7d8597; font-size: 13px; }
                    for dot in 3: Rectangle {
                        x: 52px + (Lang.zh ? 46px : 60px) + dot * 12px; y: 6px; width: 6px; height: 6px; border-radius: 3px; background: #7aa2ff;
                        opacity: 0.25 + 0.75 * max(0, sin(360deg * mod(animation-tick(), 1000ms) / 1000ms - dot * 52deg));
                    }
                }
            }
        }
    }

    // The box a request is typed into: the ask key, or "Ask…" in the menu.
    export component Ask inherits Window {
        title: "Ask Updraft";
        always-on-top: true;
        no-frame: true;
        background: transparent;
        width: 600px;
        height: 132px;
        in property <int> focus-tick;
        in property <string> mode;
        callback send(string);
        callback closed();
        changed focus-tick => { box.focus(); }
        init => { Palette.color-scheme = ColorScheme.dark; }
        forward-focus: box;

        Rectangle {
            border-radius: 20px;
            border-width: 1px;
            border-color: #a0b4ff55;
            background: @linear-gradient(180deg, #191c29fa 0%, #0c0e14fa 100%);
            scope := FocusScope {
                key-pressed(event) => {
                    if (event.text == Key.Escape) { root.closed(); return accept; }
                    return reject;
                }
                VerticalLayout {
                    padding: 20px;
                    spacing: 10px;
                    HorizontalLayout {
                        spacing: 10px;
                        Text { text: Lang.zh ? "要我做什么？" : "What should I do?"; color: #eef0f5; font-size: 15px; font-weight: 700; vertical-alignment: center; }
                        Text { text: root.mode; color: #8a93a8; font-size: 11px; vertical-alignment: center; horizontal-stretch: 1; }
                        Rectangle {
                            width: 24px; height: 24px; border-radius: 7px; background: close.has-hover ? #2a2e3a : transparent;
                            Text { text: "×"; color: #aab2c5; font-size: 17px; }
                            close := TouchArea { clicked => { root.closed(); } }
                        }
                    }
                    box := LineEdit {
                        font-size: 15px;
                        accepted(text) => {
                            if (text != "") { root.send(text); }
                            self.text = "";
                        }
                    }
                    Text { text: Lang.zh ? "回车发送 · Esc 关闭" : "Enter to send · Esc to close"; color: #7d8597; font-size: 11px; }
                }
            }
        }
    }

    // A question Updraft needs answered before it goes on. No answer in time counts as no.
    export component Confirm inherits Window {
        title: "Updraft asks";
        always-on-top: true;
        no-frame: true;
        background: transparent;
        width: 520px;
        height: 196px;
        in property <string> question;
        in property <int> left;
        callback answered(bool);
        init => { Palette.color-scheme = ColorScheme.dark; }

        Rectangle {
            border-radius: 20px;
            border-width: 1px;
            border-color: #ffb00088;
            background: @linear-gradient(180deg, #191c29fa 0%, #0c0e14fa 100%);
            VerticalLayout {
                padding: 22px;
                spacing: 12px;
                Text { text: Lang.zh ? "Updraft 想确认" : "Updraft asks"; color: #ffb000; font-size: 12px; font-weight: 700; }
                Text { text: root.question; color: #eef0f5; font-size: 15px; wrap: word-wrap; overflow: elide; vertical-stretch: 1; }
                HorizontalLayout {
                    spacing: 10px;
                    alignment: end;
                    Pill { label: (Lang.zh ? "不要" : "No") + (root.left > 0 ? "  (" + root.left + ")" : ""); tone: #8f98ad; clicked => { root.answered(false); } }
                    Pill { label: Lang.zh ? "可以" : "Yes"; tone: #39d0b8; clicked => { root.answered(true); } }
                }
            }
        }
    }
}
