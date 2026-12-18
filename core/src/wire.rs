//! The two realtime services Live can talk to, behind one set of calls. A port of
//! `updraft/livewire.py`.
//!
//! The Live session knows nothing about message formats: it asks a wire for the messages to send
//! and hands it each message that arrives; `read` turns that into the same few events for both.
//!
//! |                 | OpenAI Realtime             | Gemini Live                                   |
//! |-----------------|-----------------------------|-----------------------------------------------|
//! | microphone      | 24 kHz                      | 16 kHz                                        |
//! | replies         | text, or voice              | voice only; its transcript is shown           |
//! | pictures        | items we can take out again | a stream, one a second at most                |
//! | holding a reply | yes (the "for me?" check)   | no: it answers as soon as you pause           |
//! | session length  | about an hour               | about 10 minutes a socket; a handle carries on |

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::Settings;
use crate::live::{self, Event};

pub const GEMINI_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
pub const GEMINI_MODEL: &str = "gemini-4-live";
/// How long Google keeps a session that can be picked up again.
const HANDLE_LASTS: Duration = Duration::from_secs(2 * 60 * 60);

fn cjk(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
}

/// Gemini writes Chinese with a space between words ("请 点击 发送"): take those out again.
pub fn close_cjk_gaps(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let end = (i..chars.len()).find(|&j| !chars[j].is_whitespace()).unwrap_or(chars.len());
            let between = i > 0 && end < chars.len() && cjk(chars[i - 1]) && cjk(chars[end]);
            if !between {
                out.extend(&chars[i..end]);
            }
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[derive(Default)]
pub struct Gemini {
    /// Lets the next socket carry this conversation on.
    pub handle: String,
    handle_at: Option<Instant>,
    /// What the person is saying, as it arrives in pieces.
    words: String,
    speaking: bool,
    usage: (i64, i64),
}

pub enum Wire {
    OpenAi,
    Gemini(Gemini),
}

impl Wire {
    /// The wire `live_provider` names; OpenAI for anything else.
    pub fn for_settings(cfg: &Settings) -> Wire {
        match cfg.text("live_provider").to_lowercase().as_str() {
            "gemini" => Wire::Gemini(Gemini::default()),
            _ => Wire::OpenAi,
        }
    }

    pub fn gemini(&self) -> bool {
        matches!(self, Wire::Gemini(_))
    }

    /// Who the microphone and the screen are shared with.
    pub fn recipient(&self) -> &'static str {
        if self.gemini() { "Google" } else { live::RECIPIENT }
    }

    pub fn key_name(&self) -> &'static str {
        if self.gemini() { "gemini" } else { "openai" }
    }

    pub fn default_model(&self) -> &'static str {
        if self.gemini() { GEMINI_MODEL } else { live::MODEL }
    }

    pub fn mic_rate(&self) -> u32 {
        if self.gemini() { 16_000 } else { live::RATE }
    }

    /// Pictures are items we delete ourselves (OpenAI), or a stream the service trims (Gemini).
    pub fn keeps_images(&self) -> bool {
        !self.gemini()
    }

    /// The least time between two pictures.
    pub fn image_gap(&self) -> Duration {
        Duration::from_secs(if self.gemini() { 1 } else { 0 })
    }

    pub fn can_hold_reply(&self) -> bool {
        !self.gemini()
    }

    /// Where to connect, and the header the key travels in: (address, header, value).
    pub fn address(&self, model: &str, key: &str) -> (String, &'static str, String) {
        if self.gemini() {
            (GEMINI_URL.to_string(), "x-goog-api-key", key.to_string())
        } else {
            (live::address(model), "Authorization", format!("Bearer {key}"))
        }
    }

    /// The first message of a connection.
    pub fn setup(&mut self, prompt: &str, cfg: &Settings, speak: bool, respond: bool, close_mic: bool) -> Value {
        let Wire::Gemini(g) = self else {
            let voice = match cfg.text("live_voice_name") {
                "" => "marin",
                voice => voice,
            };
            return live::session_update(prompt, speak, voice, live::silence_ms(cfg), respond, live::hearing_hint(cfg), close_mic);
        };
        let model = match cfg.text("live_model") {
            "" => GEMINI_MODEL,
            model => model,
        };
        let resolution = match cfg.text("live_media_resolution") {
            "" => "MEDIA_RESOLUTION_MEDIUM",
            named => named,
        };
        // this family only answers aloud
        let mut generation = json!({"responseModalities": ["AUDIO"], "mediaResolution": resolution});
        if !cfg.text("live_gemini_voice").is_empty() {
            generation["speechConfig"] = json!({"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": cfg.text("live_gemini_voice")}}});
        }
        let mut prompt = prompt.to_string();
        if !cfg.text("stt_language").is_empty() {
            prompt.push_str(&format!("\n\nThe person speaks {}.", cfg.text("stt_language")));
        } else if cfg.text("language") == "zh" {
            prompt.push_str("\n\nThe person speaks Mandarin Chinese and English, often mixed in one sentence.");
        }
        let declarations: Vec<Value> = live::tools()
            .as_array()
            .map(|tools| tools.iter().map(|t| json!({"name": t["name"], "description": t["description"], "parameters": t["parameters"]})).collect())
            .unwrap_or_default();
        let resumption = match g.handle_at {
            Some(at) if !g.handle.is_empty() && at.elapsed() < HANDLE_LASTS => json!({"handle": g.handle}),
            _ => json!({}),
        };
        (g.words, g.speaking) = (String::new(), false);
        json!({"setup": {
            "model": if model.starts_with("models/") { model.to_string() } else { format!("models/{model}") },
            "generationConfig": generation,
            "systemInstruction": {"parts": [{"text": prompt}]},
            "tools": [{"functionDeclarations": declarations}],
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
            "realtimeInputConfig": {"activityHandling": "START_OF_ACTIVITY_INTERRUPTS",
                                    "automaticActivityDetection": {"silenceDurationMs": live::silence_ms(cfg), "prefixPaddingMs": 300,
                                                                   "endOfSpeechSensitivity": "END_SENSITIVITY_HIGH"}},
            // or sound plus pictures end after two minutes
            "contextWindowCompression": {"slidingWindow": {}},
            "sessionResumption": resumption,
        }})
    }

    /// Has the service said it is ready for sound? OpenAI is, as soon as the socket is open.
    pub fn is_ready(&self, message: &Value) -> bool {
        !self.gemini() || message.get("setupComplete").is_some() || message.get("setup_complete").is_some()
    }

    /// What a message from the service means.
    pub fn read(&mut self, message: &Value) -> Vec<Event> {
        match self {
            Wire::OpenAi => live::read_event(message).into_iter().collect(),
            Wire::Gemini(g) => g.read(message),
        }
    }

    pub fn audio(&self, pcm_b64: &str) -> Value {
        if self.gemini() {
            json!({"realtimeInput": {"audio": {"mimeType": "audio/pcm;rate=16000", "data": pcm_b64}}})
        } else {
            live::audio_message(pcm_b64)
        }
    }

    /// Stop the reply now arriving. Gemini has no such message: what still arrives is dropped.
    pub fn cancel(&self) -> Vec<Value> {
        if self.gemini() { vec![] } else { vec![live::cancel_message()] }
    }

    /// Ask for a reply. Gemini answers by itself.
    pub fn respond(&self) -> Vec<Value> {
        if self.gemini() { vec![] } else { vec![live::respond_message()] }
    }

    pub fn text(&self, text: &str, respond: bool) -> Vec<Value> {
        if self.gemini() {
            return vec![if respond {
                json!({"realtimeInput": {"text": text}})
            } else {
                json!({"clientContent": {"turns": [{"role": "user", "parts": [{"text": text}]}], "turnComplete": false}})
            }];
        }
        let mut out = vec![live::text_message(text)];
        if respond {
            out.push(live::respond_message());
        }
        out
    }

    pub fn tool_result(&self, call_id: &str, name: &str, result: &Value, respond: bool) -> Vec<Value> {
        if self.gemini() {
            return vec![json!({"toolResponse": {"functionResponses": [{"id": call_id, "name": name, "response": result}]}})];
        }
        let mut out = vec![live::tool_result_message(call_id, result)];
        if respond {
            out.push(live::respond_message());
        }
        out
    }

    /// A picture of the screen; `text` rides along when nobody asked for the look.
    pub fn image(&self, item: &str, jpeg_b64: &str, text: Option<&str>) -> Vec<Value> {
        if !self.gemini() {
            return vec![live::image_message(item, jpeg_b64, text)];
        }
        let mut out = vec![json!({"realtimeInput": {"video": {"mimeType": "image/jpeg", "data": jpeg_b64}}})];
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            // Without the words (the window, the numbered controls) the model has the picture only
            // and guesses at control numbers. They go in as context that asks for no reply.
            out.extend(self.text(text, false));
        }
        out
    }

    pub fn forget(&self, item: &str) -> Vec<Value> {
        if self.gemini() { vec![] } else { vec![live::forget_message(item)] }
    }
}

impl Gemini {
    /// The person's sentence is over: the service has started on its answer.
    fn said(&mut self, out: &mut Vec<Event>) {
        if self.speaking {
            let words = close_cjk_gaps(std::mem::take(&mut self.words).trim());
            self.speaking = false;
            out.push(Event::Speech(false));
            out.push(Event::Heard(words));
        }
    }

    fn started(&mut self, out: &mut Vec<Event>) {
        if !self.speaking {
            self.speaking = true;
            out.push(Event::Speech(true));
        }
    }

    fn read(&mut self, message: &Value) -> Vec<Event> {
        let mut out = Vec::new();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        if let Some(error) = message.get("error") {
            let code = ["status", "code"].iter().filter_map(|name| error.get(name)).map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).find(|s| !s.is_empty() && s != "null");
            let why: String = text(&error["message"]).chars().take(200).collect();
            return vec![Event::Error(code.unwrap_or_else(|| "error".into()), why)];
        }
        if let Some(update) = message.get("sessionResumptionUpdate").filter(|u| u.is_object()) {
            let handle = text(&update["newHandle"]);
            if update["resumable"].as_bool() == Some(true) && !handle.is_empty() {
                (self.handle, self.handle_at) = (handle, Some(Instant::now()));
            }
        }
        if let Some(meta) = message.get("usageMetadata").filter(|m| m.is_object()) {
            let count = |name: &str| meta[name].as_i64().unwrap_or(0);
            self.usage = (count("promptTokenCount"), count("responseTokenCount") + count("thoughtsTokenCount"));
        }
        if message["voiceActivity"]["type"].as_str() == Some("ACTIVITY_START") {
            self.started(&mut out);
        }
        if let Some(content) = message.get("serverContent").filter(|c| c.is_object()) {
            let heard = text(&content["inputTranscription"]["text"]);
            if !heard.is_empty() {
                self.started(&mut out);
                self.words.push_str(&heard);
                if content["inputTranscription"]["finished"].as_bool() == Some(true) {
                    self.said(&mut out);
                }
            }
            if content["interrupted"].as_bool() == Some(true) {
                self.started(&mut out); // they talked over it; their words follow
            }
            for part in content["modelTurn"]["parts"].as_array().into_iter().flatten() {
                if !part.is_object() || part["thought"].as_bool() == Some(true) {
                    continue;
                }
                let (sound, words) = (text(&part["inlineData"]["data"]), text(&part["text"]));
                if !sound.is_empty() {
                    self.said(&mut out);
                    out.push(Event::Audio(sound));
                } else if !words.is_empty() {
                    self.said(&mut out);
                    out.push(Event::Reply(words, false));
                }
            }
            let spoken = text(&content["outputTranscription"]["text"]);
            if !spoken.is_empty() {
                self.said(&mut out);
                out.push(Event::Reply(spoken, false));
            }
            if content["turnComplete"].as_bool() == Some(true) {
                self.said(&mut out);
                let (tokens_in, tokens_out) = std::mem::take(&mut self.usage);
                out.push(Event::Reply(String::new(), true));
                out.push(Event::Done("completed".into(), tokens_in, tokens_out));
            }
        }
        if let Some(call) = message.get("toolCall").filter(|c| c.is_object()) {
            self.said(&mut out);
            for function in call["functionCalls"].as_array().into_iter().flatten() {
                let arguments = match &function["args"] {
                    Value::Object(arguments) => Some(arguments.clone()),
                    Value::Null => Some(serde_json::Map::new()),
                    _ => None,
                };
                out.push(Event::Call(text(&function["id"]), text(&function["name"]), arguments));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gemini() -> Wire {
        Wire::Gemini(Gemini::default())
    }

    #[test]
    fn a_spoken_turn_becomes_the_same_events_as_openai_gives() {
        let mut wire = gemini();
        assert_eq!(wire.read(&json!({"serverContent": {"inputTranscription": {"text": "请 点击"}}})), [Event::Speech(true)]);
        assert_eq!(wire.read(&json!({"serverContent": {"inputTranscription": {"text": " 发送 now"}}})), []);
        let events = wire.read(&json!({"serverContent": {"modelTurn": {"parts": [{"thought": true, "text": "hidden"}, {"inlineData": {"data": "AAAA"}}]}}}));
        assert_eq!(events, [Event::Speech(false), Event::Heard("请点击发送 now".into()), Event::Audio("AAAA".into())]);
        assert_eq!(wire.read(&json!({"serverContent": {"outputTranscription": {"text": "Sent."}}})), [Event::Reply("Sent.".into(), false)]);
        let end = wire.read(&json!({"usageMetadata": {"promptTokenCount": 10, "responseTokenCount": 3, "thoughtsTokenCount": 2}, "serverContent": {"turnComplete": true}}));
        assert_eq!(end, [Event::Reply(String::new(), true), Event::Done("completed".into(), 10, 5)]);
    }

    #[test]
    fn tool_calls_errors_and_the_handle() {
        let mut wire = gemini();
        let calls = wire.read(&json!({"toolCall": {"functionCalls": [{"id": "c1", "name": "look"}, {"id": "c2", "name": "act", "args": "bad"}]}}));
        assert_eq!(calls, [Event::Call("c1".into(), "look".into(), Some(serde_json::Map::new())), Event::Call("c2".into(), "act".into(), None)]);
        assert_eq!(wire.read(&json!({"error": {"code": 429, "message": "slow down"}})), [Event::Error("429".into(), "slow down".into())]);
        assert!(wire.read(&json!({"sessionResumptionUpdate": {"resumable": true, "newHandle": "h-1"}})).is_empty());
        let cfg = Settings::with(json!({"live_provider": "gemini"}));
        let setup = wire.setup("be brief", &cfg, true, true, false);
        assert_eq!(setup["setup"]["sessionResumption"]["handle"], "h-1");
        assert_eq!(setup["setup"]["model"], "models/gemini-4-live");
        assert_eq!(setup["setup"]["tools"][0]["functionDeclarations"].as_array().map(Vec::len), live::tools().as_array().map(Vec::len));
        assert!(!wire.is_ready(&json!({"serverContent": {}})) && wire.is_ready(&json!({"setupComplete": {}})));
    }

    #[test]
    fn what_is_sent_differs_by_service() {
        let (openai, google) = (Wire::OpenAi, gemini());
        assert_eq!(openai.text("hi", true).len(), 2);
        assert_eq!(google.text("hi", true), [json!({"realtimeInput": {"text": "hi"}})]);
        assert!(google.cancel().is_empty() && google.respond().is_empty() && google.forget("img_1").is_empty());
        assert_eq!(google.image("img_1", "QUJD", Some("the screen")).len(), 2);
        assert_eq!(google.tool_result("c1", "look", &json!({"ok": true}), true)[0]["toolResponse"]["functionResponses"][0]["name"], "look");
        assert_eq!((openai.mic_rate(), google.mic_rate()), (24_000, 16_000));
        assert_eq!(google.address("m", "the-key").1, "x-goog-api-key");
        assert!(!google.address("m", "the-key").0.contains("the-key"));
        assert_eq!(close_cjk_gaps("打开 记事本 and type 你 好"), "打开记事本 and type 你好");
    }
}
