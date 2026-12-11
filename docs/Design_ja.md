# PolySick 詳細設計書（Detailed Design Document）

本書は [Spec_ja.md](file:///C:/Users/rift/src/PolySick/docs/Spec_ja.md)（Polyllop型 ポリメーター／ポリリズム・MIDIシーケンサー VST3 要件定義書）に基づき、Rust (`nih-plug` + `nih_plug_egui`) による実装を迷いなく遂行するためのアーキテクチャ、データ構造、リアルタイム音声／MIDI処理アルゴリズム、ロックフリースレッド間通信、UI設計、MIDI書き出し、および CI/CD・テスト計画を定義する詳細設計書である。

---

## 1. アーキテクチャ概要と設計原則

### 1.1 リアルタイム安全性（Real-Time Safety）の絶対原則
オーディオスレッド（`Plugin::process()`）内では以下の制約を厳守する。

1. **ヒープアロケーション完全禁止**: `Vec`, `Box`, `String`, `HashMap` 等の動的確保・再確保を一切行わない。すべてのバッファ・イベントキューは固定長配列（スタックまたは構造体インライン配列）で事前確保する。
2. **ロック完全禁止**: `Mutex`, `RwLock` 等のOSブロッキング同期プリミティブを `process()` 内で一切使用しない（`try_lock` によるデータ欠落も避け、`Atomic*` による Wait-Free 読み書きを採用する）。
3. **システムコール・I/O禁止**: ファイル読み書き、時刻取得、ログ出力、パニック誘発処理をオーディオスレッドに入れない。

### 1.2 Ableton Live 等主要DAWでの VST3 MIDIルーティング互換設計
VST3 規格および Ableton Live の仕様上、**オーディオ入出力を持たない純粋な MIDI Effect VST3 は MIDI トラックへ挿入できない／`MIDI From` のルーティング元として認識されない**制限がある。これを解決するため、プラグイン宣言は以下の構成とする。

* **VST3 サブカテゴリ**: `Vst3SubCategory::Instrument` および `Vst3SubCategory::Synth`（または `Instrument` 単体）を指定し、MIDI トラック先頭スロットへ直接配置可能にする。
* **ダミー・ステレオ音声出力**: Pure MIDI プラグイン（音声入出力なし）にすると一部 DAW で読み込み拒否やルーティング制限を受けるため、`AUDIO_IO_LAYOUTS` に 0入力・2出力（ダミーステレオ出力バス）を明示定義し、`process()` 内では出力バッファをゼロクリア（無音出力）する。

```rust
const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
    main_input_channels: None,
    // AudioIOLayout::main_output_channels は Option<NonZeroU32> 型
    main_output_channels: NonZeroU32::new(2),
    aux_input_ports: &[],
    aux_output_ports: &[],
    names: PortNames::const_default(),
}];
```
* **MIDI 入出力設定**:
  * `MIDI_INPUT = MidiConfig::MidiCCs`（外部MIDIスルーや将来的なトランスポーズ入力に対応可能。デフォルトは内部生成イベントのみ出力）
  * `MIDI_OUTPUT = MidiConfig::MidiCCs`（`NoteOn`, `NoteOff` に加え、Phase 4 の `NoteEvent::MidiCC` 出力を有効化するため `MidiCCs` を指定）
* **プラグインレイテンシ**: `0 samples`（負のマイクロタイミングシフトも位相オフセット方式でゼロレイテンシ処理する）。

### 1.3 システム全体データフロー図

```mermaid
flowchart LR
    subgraph DAW["DAW Host (Ableton Live etc.)"]
        Transport["Transport\n(BPM, pos_beats, playing, time_sig)"]
        Automation["VST3 Parameter Automation"]
        ProjectState["Project Save / Load\n(JSON State)"]
        MidiOut["VST3 Event Output\n(NoteOn / NoteOff / MidiCC)"]
    end

    subgraph Shared["Lock-Free Shared Memory (Arc)"]
        Params["PolySickParams\n(nih-plug Atomic Params)"]
        StepMatrix["SharedSequencerState\n([[AtomicU64; 32]; 8] +\n[[AtomicU32; 32]; 8])"]
        UiFeedback["UiFeedbackState\n(Playheads & Trigger Pulses\nAtomicU8 / AtomicU32)"]
    end

    subgraph AudioThread["Audio / MIDI Thread (process)"]
        Engine["SequencerEngine\n(Zero-Alloc / Wait-Free)"]
        Pass1["Pass 1: Per-Lane Timing,\nStep Walk, Prob & Ratchet"]
        Pass2["Pass 2: Inter-Lane Logic\n(Exclude / Duck) & Scale Quantize"]
        CcEngine["CC Modulator Engine\n(Step / S&H / Smooth)"]
        VoiceMgr["Voice & Anti-Hang Tracker"]
    end

    subgraph UiThread["GUI Thread (nih_plug_egui @ 60fps)"]
        MatrixView["8x32 Matrix Grid Widget"]
        BarEditor["Multi-Param Bar Drag Editor"]
        Inspector["Groove / Euclidean / CC Inspector"]
    end

    Transport --> Engine
    Automation --> Params
    Params --> Engine
    StepMatrix <-->|"AtomicU64 Relaxed"| UiThread
    StepMatrix -->|"AtomicU64 Load"| Engine
    ProjectState <-->|"PersistentField (serde JSON)"| StepMatrix
    Params <-->|"ParamSetter"| UiThread

    Engine --> Pass1 --> Pass2 --> VoiceMgr --> MidiOut
    Engine --> CcEngine --> MidiOut
    Engine -->|"Atomic Store"| UiFeedback
    UiFeedback -->|"Atomic Load"| UiThread
```

---

## 2. ディレクトリ・モジュール構成

`nih-plug` 標準の `cargo xtask bundle` ワークスペース構成を採用する。

```text
PolySick/
├── .github/
│   └── workflows/
│       └── build-vst3.yml      # GitHub Actions (Windows x86_64 + macOS Universal Binary 自動ビルド)
├── .cargo/
│   └── config.toml             # cargo xtask エイリアス定義
├── Cargo.toml                  # ルートパッケージ (polysick) + workspace 定義
├── bundler.toml                # VST3 バンドルメタデータ定義 (表示名: PolySick)
├── docs/
│   ├── Spec_ja.md              # 要件定義書（日本語）
│   ├── Design_ja.md            # 詳細設計書（日本語・本書）
│   ├── Spec_en.md              # Requirements Specification (English)
│   └── Design_en.md            # Detailed Design Document (English)
├── xtask/
│   ├── Cargo.toml              # nih_plug_xtask 依存定義
│   └── src/
│       └── main.rs             # cargo xtask bundle エントリポイント
└── src/
    ├── lib.rs                  # PolySick 構造体、Plugin / Vst3Plugin トレイト実装
    ├── params.rs               # PolySickParams, LaneParams, 各種 Enum 定義
    ├── state.rs                # 64bitパック StepData, SharedSequencerState, PersistentField, UiFeedbackState
    ├── midi_export.rs          # Standard MIDI File (.mid) Format 0/1 オフライン書き出しエンジン
    ├── engine/
    │   ├── mod.rs              # SequencerEngine 本体、2パスブロック処理、FixedEventBuffer
    │   ├── transport.rs        # TransportSnapshot（テスト分離用抽象構造体）、Sync Reset 境界検出
    │   ├── lane.rs             # LaneRuntime、位相計算、再生方向ウォーカー、Swing/Shift、Ratchet展開
    │   ├── voice.rs            # ActiveVoiceState、TIE/Legato ノート遷移、Mute/Stop 時のノートオフ保証
    │   ├── scale.rs            # スケール定義テーブル、度数／半音スナップ計算
    │   ├── prng.rs             # Xoshiro128++ 軽量・非アロケーション疑似乱数生成器
    │   ├── euclidean.rs        # スタック完結型 Bjorklund ユークリッドリズム生成アルゴリズム
    │   ├── inter_lane.rs       # レーン間ロジック（排他 Skip / ダッキング Duck）解決器
    │   └── cc_mod.rs           # ポリメーター MIDI CC モジュレーター（Step / S&H / Smooth補間）
    └── editor/
        ├── mod.rs              # create_editor(), リサイズ可能レイアウト骨格, カラーテーマ定義
        ├── top_bar.rs          # グローバル設定（Scale, Sync Reset, Fill, Copy/Paste/Rand, Export MIDI）
        ├── matrix.rs           # 8×32 マトリクス俯瞰ビュー＆ループ窓ハンドル描画カスタムWidget
        ├── bar_editor.rs       # Velocity/Pitch/Gate/Prob/Ratchet/CC 一括ドラッグ編集バーグラフWidget
        └── inspector.rs        # 選択レーン詳細設定（Groove, Euclidean, Inter-Lane, CC 設定パネル）
```

### 2.1 `Cargo.toml` 依存クレート仕様

```toml
[package]
name = "polysick"
version = "0.1.0"
edition = "2021"
authors = ["PolySick Developers"]
license = "GPL-3.0-or-later"

[lib]
crate-type = ["cdylib", "lib"] # "lib" を含めることで統合テスト・ベンチマークを可能にする

[dependencies]
nih_plug = { git = "https://github.com/robbert-vdh/nih-plug.git", features = ["assert_process_allocs"] }
nih_plug_egui = { git = "https://github.com/robbert-vdh/nih-plug.git" }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
atomic_float = "1.1"

[workspace]
members = ["xtask"]

[profile.release]
lto = "thin"
strip = "symbols"
```
> **設計ポイント**: `nih_plug` の `assert_process_allocs` フィーチャを有効化することで、デバッグビルド実行時に `process()` 内で万が一ヒープ確保が発生した場合に即座に検出・アサートできる。

---

## 3. データ構造とロックフリー状態共有設計

### 3.1 定数定義

```rust
pub const NUM_LANES: usize = 8;
pub const MAX_STEPS: usize = 32;
pub const MAX_RATCHETS: u8 = 4;
/// 1オーディオブロックあたり保持可能な最大出力MIDIイベント数（固定長）
pub const MAX_BLOCK_EVENTS: usize = 512;
/// 1オーディオブロックあたり1レーンが生成し得る最大トリガー候補数
pub const MAX_LANE_TRIGGERS_PER_BLOCK: usize = 32;
/// Smooth CC モード時の制御レート間引き間隔（サンプル数: 48kHz時 約750Hz）
pub const CC_SMOOTH_INTERVAL_SAMPLES: u32 = 64;
```
> **Phase 1 からの前方互換性**: Phase 1 の UI スコープは 16 ステップ表示であっても、内部配列およびシリアライズ形式は最初から `MAX_STEPS = 32`（デフォルト `end_step = 16`）で確保する。これにより Phase 1 で保存した DAW プロジェクトを Phase 2〜4 でそのまま破損なく読み込める。

### 3.2 64-bit アトミックパック方式による `StepData`

`8レーン × 32ステップ = 256個` のステップデータを個別の DAW オートメーションパラメータとして公開すると（`256 × 6項目 = 1,536 パラメータ`）、DAW のパラメータリストが汚染され操作性が著しく低下する。一方で `RwLock` を使うとリアルタイム制約に違反する。

そこで、**1ステップの全情報をちょうど 8 bytes (64 bits) にビットパックし、`AtomicU64` 1個として保持する**。これにより：
* CPU の単一 64-bit アトミック命令（`load(Ordering::Relaxed)` / `store(Ordering::Relaxed)`）だけで UI スレッド・オーディオスレッド間を完全ロックフリー（Wait-Free）通信できる。
* 同一ステップ内のフィールド更新が途中で裂ける（Tearing）ことがない。
* 全 8×32 マトリクスがわずか `2,048 bytes (2 KB)` に収まり、L1 キャッシュに常駐する。

#### `StepData` メモリレイアウト（64 bits）

| Byte | Bits | フィールド名 | 型 / 値域 | デフォルト値 | 説明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0` | `0..8` | `state` | `StepState` (`0`: Off, `1`: On, `2`: Tie) | `0` (Off) | 発音状態（OFF / ON / TIE連結） |
| `1` | `8..16` | `pitch_offset` | `i8` (`-24..=+24`, UI標準 `-14..=+14`) | `0` | 半音またはスケール度数オフセット |
| `2` | `16..24` | `velocity` | `u8` (`1..=127`) | `100` | MIDI ベロシティ |
| `3` | `24..32` | `gate_pct` | `u8` (`10..=100`) | `50` | ステップ長に対するゲート長比率 (%) |
| `4` | `32..40` | `probability` | `u8` (`0..=100`) | `100` | 発音確率 (%)（`trig_cond == Probability` 時に使用） |
| `5` | `40..48` | `trig_cond` | `TrigCondition` (`u8` enum `0..=21`) | `0` (Prob) | `1:2`, `2:4`, `Fill`, `!Fill`, `1st`, `!1st` 等の条件 |
| `6` | `48..56` | `ratchet_count` | `u8` (`1..=4`) | `1` | 1ステップ内の連打分割数 |
| `7` | `56..64` | `ratchet_decay` | `i8` (`-100..=+100`) | `0` | 連打ベロシティ減衰(`+`)／クレッシェンド(`-`)カーブ (%) |

```rust
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    Off = 0,
    On = 1,
    Tie = 2,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrigCondition {
    Probability = 0, // probability (0..=100%) に従う
    First = 1,       // ループ初回のみ (1st)
    NotFirst = 2,    // ループ2周目以降 (!1st)
    Fill = 3,        // Global Fill ON 時のみ
    NotFill = 4,     // Global Fill OFF 時のみ
    Prev = 5,        // 同レーンの直前ステップが発音した場合のみ
    NotPrev = 6,     // 同レーンの直前ステップが非発音の場合のみ
    Ratio1_2 = 7,    Ratio2_2 = 8,
    Ratio1_3 = 9,    Ratio2_3 = 10,   Ratio3_3 = 11,
    Ratio1_4 = 12,   Ratio2_4 = 13,   Ratio3_4 = 14,   Ratio4_4 = 15,
    Ratio1_8 = 16,   Ratio2_8 = 17,   Ratio4_8 = 18,   Ratio8_8 = 19,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepData {
    pub state: StepState,
    pub pitch_offset: i8,
    pub velocity: u8,
    pub gate_pct: u8,
    pub probability: u8,
    pub trig_cond: TrigCondition,
    pub ratchet_count: u8,
    pub ratchet_decay: i8,
}

impl StepData {
    pub const DEFAULT: Self = Self {
        state: StepState::Off,
        pitch_offset: 0,
        velocity: 100,
        gate_pct: 50,
        probability: 100,
        trig_cond: TrigCondition::Probability,
        ratchet_count: 1,
        ratchet_decay: 0,
    };

    #[inline]
    pub fn to_u64(self) -> u64 {
        u64::from_le_bytes([
            self.state as u8,
            self.pitch_offset as u8,
            self.velocity.clamp(1, 127),
            self.gate_pct.clamp(10, 100),
            self.probability.clamp(0, 100),
            self.trig_cond as u8,
            self.ratchet_count.clamp(1, MAX_RATCHETS),
            self.ratchet_decay.clamp(-100, 100) as u8,
        ])
    }

    #[inline]
    pub fn from_u64(raw: u64) -> Self {
        let b = raw.to_le_bytes();
        Self {
            state: StepState::from_u8(b[0]),
            pitch_offset: (b[1] as i8).clamp(-24, 24),
            velocity: b[2].clamp(1, 127),
            gate_pct: b[3].clamp(10, 100),
            probability: b[4].clamp(0, 100),
            trig_cond: TrigCondition::from_u8(b[5]),
            ratchet_count: b[6].clamp(1, MAX_RATCHETS),
            ratchet_decay: (b[7] as i8).clamp(-100, 100),
        }
    }
}
```

### 3.3 32-bit アトミックパック方式による `CcStepData`

ポリメーター CC モジュレーター用のステップデータ（8レーン × 32ステップ）は 4 bytes (`AtomicU32`, 計 `1 KB`) にパックする。

| Byte | フィールド名 | 型 / 値域 | デフォルト値 | 説明 |
| :--- | :--- | :--- | :--- | :--- |
| `0` | `mode` | `CcStepMode` (`0`: Hold/Skip, `1`: Fixed, `2`: SampleAndHold) | `1` (Fixed) | ステップ動作 |
| `1` | `value` | `u8` (`0..=127`) | `64` | 基準 CC 値 |
| `2` | `rand_depth` | `u8` (`0..=127`) | `0` | S&H 時のランダム変動幅 (`±rand_depth`) |
| `3` | `curve` | `CcCurve` (`0`: Step, `1`: Linear, `2`: SmoothCosine) | `0` (Step) | 次ステップへの補間カーブ |

### 3.4 `SharedSequencerState` と `PersistentField` 永続化実装

DAW プロジェクト保存・復元のため、`SharedSequencerState` に `nih_plug::params::persist::PersistentField` を実装する。これにより `RwLock` を一切介さず、JSON 文字列と `AtomicU64` / `AtomicU32` 配列を相互変換する。

```rust
#[derive(Serialize, Deserialize)]
pub struct SerializedSequencerState {
    pub schema_version: u32, // 初期値 1（将来のマイグレーション用）
    pub steps: [[StepData; MAX_STEPS]; NUM_LANES],
    pub cc_steps: [[CcStepData; MAX_STEPS]; NUM_LANES],
}

pub struct SharedSequencerState {
    pub steps: [[AtomicU64; MAX_STEPS]; NUM_LANES],
    pub cc_steps: [[AtomicU32; MAX_STEPS]; NUM_LANES],
}

impl<'a> PersistentField<'a, SerializedSequencerState> for Arc<SharedSequencerState> {
    fn set(&self, new_value: SerializedSequencerState) {
        for lane in 0..NUM_LANES {
            for step in 0..MAX_STEPS {
                self.steps[lane][step].store(new_value.steps[lane][step].to_u64(), Ordering::Relaxed);
                self.cc_steps[lane][step].store(new_value.cc_steps[lane][step].to_u32(), Ordering::Relaxed);
            }
        }
    }

    fn map<F, R>(&self, f: F) -> R
    where
        F: Fn(&SerializedSequencerState) -> R,
    {
        // map() は DAW プロジェクト保存時（非RTスレッド）のみ呼ばれる
        let snapshot = self.snapshot_to_serialized();
        f(&snapshot)
    }
}
```

### 3.5 `UiFeedbackState`（Audio Thread → UI Thread 状態通知）

プレイヘッド位置および発音フラッシュ演出を 60fps で描画するため、以下の固定長アトミック構造体を `Arc<UiFeedbackState>` で共有する。

```rust
pub struct UiFeedbackState {
    pub is_playing: AtomicBool,
    pub current_bpm_x100: AtomicU32,                // BPM * 100 (例: 12050 = 120.50 BPM)
    pub current_beat_bits: AtomicU64,               // f64::to_bits(pos_beats)
    pub active_step: [AtomicU8; NUM_LANES],         // 0..=31, 停止時は 255
    pub active_cc_step: [AtomicU8; NUM_LANES],      // 0..=31, 無効/停止時は 255
    pub last_trig_vel: [AtomicU8; NUM_LANES],       // 直近発音ベロシティ (1..=127)
    pub trig_counter: [AtomicU32; NUM_LANES],       // 発音ごとに fetch_add(1)（UI側で変化検知しLED発光減衰）
    pub last_cc_value: [AtomicU8; NUM_LANES],       // 直近出力CC値 (0..=127)
}
```

---

## 4. パラメータ設計（`nih-plug` `#[derive(Params)]`）

DAW オートメーションおよび MIDI Learn の対象となるパラメータ群を `PolySickParams` に定義する。合計パラメータ数は `グローバル 5個 + (レーン別 24個 × 8) = 197個` に収まり、Ableton Live 上でも軽快にオートメーション操作できる。

### 4.1 グローバルパラメータ一覧

| パラメータID | 型 | 値域 / 選択肢 | デフォルト | 説明 |
| :--- | :--- | :--- | :--- | :--- |
| `sync_reset` | `EnumParam<SyncReset>` | `Free`, `Bars1`, `Bars2`, `Bars4`, `Bars8`, `Bars16` | `Free` | 全レーン一括の小節同期リセット周期 |
| `root_key` | `EnumParam<RootKey>` | `C`, `Cs`, `D`, `Ds`, `E`, `F`, `Fs`, `G`, `Gs`, `A`, `As`, `B` | `C` | グローバル・ルートキー (`0..=11`) |
| `scale` | `EnumParam<MusicalScale>` | `Chromatic`, `Major`, `NaturalMinor`, `HarmonicMinor`, `Dorian`, `Phrygian`, `Lydian`, `Mixolydian`, `Locrian`, `MinorPentatonic`, `MajorPentatonic`, `Hirajoshi`, `InSen`, `WholeTone`, `Diminished` | `Minor` | Synth Mode レーンに適用するスケール |
| `scale_mode` | `EnumParam<ScaleQuantizeMode>` | `Degree`（度数加算）, `SemitoneSnap`（半音加算後スナップ） | `Degree` | `pitch_offset` の解釈方式 |
| `global_fill` | `BoolParam` | `false` / `true` | `false` | `Fill` / `!Fill` トリガー条件用のパフォーマンススイッチ |
| `seq_state` | `#[persist = "seq_state"]` | `Arc<SharedSequencerState>` | 初期配列 | 8×32 ステップ＆CCマトリクス永続化フィールド |

### 4.2 レーン別パラメータ一覧（`#[nested(array, group = "Track")] pub lanes: [LaneParams; 8]`）

`nih-plug` の `#[nested(array)]` により、パラメータIDには自動的に `_1` 〜 `_8` サフィックスが付与される。

| パラメータID接頭辞 | 型 | 値域 / 選択肢 | デフォルト（Track 1〜8） | 説明 |
| :--- | :--- | :--- | :--- | :--- |
| `mute` | `BoolParam` | `false` / `true` | `false` | レーンミュート |
| `solo` | `BoolParam` | `false` / `true` | `false` | レーンソロ（1つ以上ONで非Soloレーンを消音） |
| `midi_channel` | `IntParam` | `1..=16` | Track `i` → `1`（または `i`） | 出力 MIDI チャンネル（内部変換 `0..=15`） |
| `voice_mode` | `EnumParam<LaneVoiceMode>` | `Drum`, `Synth` | Trk 1-4: `Drum`, Trk 5-8: `Synth` | 固定ノート出力かピッチオフセット有効か |
| `root_note` | `IntParam` | `0..=127` (ノート名フォーマッタ付) | `[36, 38, 42, 46, 36, 48, 60, 60]` | 基準ノート（Kick=C1, Snare=D1, CH=F#1, OH=A#1, Bass=C1, Synth=C2/C3） |
| `engine_mode` | `EnumParam<EngineMode>` | `Polymeter`, `Polyrhythm` | `Polymeter` | ポリメーター／ポリリズム動作切替 |
| `start_step` | `IntParam` | `1..=32` | `1` | ループ窓の開始ステップ（1-based） |
| `end_step` | `IntParam` | `1..=32` | `16` | ループ窓の終了ステップ（1-based） |
| `clock_div` | `EnumParam<ClockDivision>` | 下表 5.1 参照（9段階） | `Mult1` (`×1 (1/16)`) | Polymeter 時のクロック分周・逓倍比 |
| `polyrhythm_span` | `EnumParam<PolyrhythmSpan>` | `Beats1`, `Beats2`, `Bar1` (4拍), `Bars2` (8拍), `Bars4` (16拍) | `Bar1` | Polyrhythm 時に `N` 等分する基準拍スパン |
| `direction` | `EnumParam<PlayDirection>` | `Forward`, `Reverse`, `Pendulum`, `PendulumRepeat`, `Random`, `Brownian` | `Forward` | ステップ進行方向 |
| `swing` | `FloatParam` | `0.0..=75.0` (%) | `0.0` | 偶数パルスの遅延量 |
| `micro_shift` | `FloatParam` | `-50.0..=50.0` (%) | `0.0` | レーン全体の前後マイクロタイミングシフト |
| `euclid_steps` | `IntParam` | `1..=32` | `16` | ユークリッド生成の総ステップ数 |
| `euclid_pulses` | `IntParam` | `0..=32` | `4` | ユークリッド生成のパルス（ON）数 |
| `euclid_rot` | `IntParam` | `0..=31` | `0` | ユークリッド生成のローテーション量 |
| `inter_source` | `EnumParam<InterLaneSource>` | `None`, `Track1` .. `Track8` | `None` | レーン間条件の参照元レーン |
| `inter_mode` | `EnumParam<InterLaneMode>` | `Off`, `Exclude`（排他スキップ）, `Duck`（減衰） | `Off` | 参照元発音時のアクション |
| `inter_duck_amt` | `FloatParam` | `0.0..=100.0` (%) | `50.0` | `Duck` モード時のベロシティ減衰率 |
| `cc_enabled` | `BoolParam` | `false` / `true` | `false` | ポリメーター CC モジュレーター有効化 |
| `cc_number` | `IntParam` | `0..=119` | `74` (Cutoff) | 出力先 MIDI CC 番号 |
| `cc_start_step` | `IntParam` | `1..=32` | `1` | CC ループ開始ステップ |
| `cc_end_step` | `IntParam` | `1..=32` | `8` | CC ループ終了ステップ |
| `cc_clock_div` | `EnumParam<ClockDivision>` | 下表 5.1 参照 | `Mult1` (`×1 (1/16)`) | CC レーン独自のクロック分周・逓倍比 |

---

## 5. コアエンジン・タイミング＆音楽ロジック設計

### 5.1 クロック分周・逓倍（Polymeter）と連符分割（Polyrhythm）の数理定義

DAW トランスポートの `pos_beats`（四分音符＝`1.0 beat`）を基準時間軸とする。`×1 (1/16)` は `0.25 beats` である。

#### `ClockDivision` 定義テーブル（SPEC 2.2 準拠＋付点／3連の曖昧性解消）

| Enum 識別子 | UI 表示ラベル | 1ステップあたりの拍数 (`step_beats`) | 音楽的音価（4/4拍子基準） |
| :--- | :--- | :--- | :--- |
| `Div8` | `÷8 (1/2)` | $2.0$ | 2分音符 |
| `Div4` | `÷4 (1/4)` | $1.0$ | 4分音符 |
| `Div3` | `÷3 (1/8D)` | $0.75$ | 付点8分音符（16分音符3つ分） |
| `Div2` | `÷2 (1/8)` | $0.5$ | 8分音符 |
| `Dotted16` | `×1.5長 (1/16D 付点)` | $0.375$ ($3/8$) | 付点16分音符（ステップ長1.5倍） |
| `Mult1` | `×1 (1/16)` | $0.25$ | 16分音符（基本パルス） |
| `Mult1_5` | `×1.5速 (1/8T 3連)` | $1/6 \approx 0.166667$ | 8分3連符（1拍6分割・速度1.5倍） |
| `Mult2` | `×2 (1/32)` | $0.125$ | 32分音符 |
| `Mult3` | `×3 (1/16T 3連)` | $1/12 \approx 0.083333$ | 16分3連符（1拍12分割・速度3倍） |

> **設計補足**: 要件定義書の `×1.5 (付点)` は「ステップ長×1.5（付点16分＝$0.375$拍）」と「クロック速度×1.5（8分3連＝$1/6$拍）」の双方に解釈され得るため、両者を明示的な選択肢として提供し、音楽制作上のあらゆるポリメーター比に対応する。

#### ループ窓の正規化
UI 上で `start_step > end_step` に設定された場合でもパニックやゼロ除算を起こさないよう、エンジン評価時に以下で正規化する（`0-based` インデックスへ変換）：
$$s_{\text{min}} = \min(\text{start\_step}, \text{end\_step}) - 1, \quad s_{\text{max}} = \max(\text{start\_step}, \text{end\_step}) - 1$$
$$L = s_{\text{max}} - s_{\text{min}} + 1 \quad (1 \le L \le 32)$$

#### Polyrhythm モード時のステップ長算出
指定スパン拍数 $B_{\text{span}}$（拍子分子・分母から算出される1小節拍数 $B_{\text{bar}} = 4.0 \times \frac{\text{numer}}{\text{denom}}$ を基準に、`1 Beat`=$1.0$, `2 Beats`=$2.0$, `1 Bar`=$B_{\text{bar}}$, `2 Bars`=$2 B_{\text{bar}}$, `4 Bars`=$4 B_{\text{bar}}$）を、有効ステップ窓数 $L$ で等分する：
$$\text{step\_beats} = \frac{B_{\text{span}}}{L}$$
たとえば `1 Bar` ($4.0$ 拍) に対して `Start=1, End=5` ($L=5$) なら $\text{step\_beats} = 0.8$ 拍（5連符）、`Start=1, End=7` ($L=7$) なら $\text{step\_beats} = 4/7$ 拍（7連符）、`Start=1, End=11` ($L=11$) なら 11連符となり、小節頭で他レーンと正確に再会するポリリズムが生成される。

### 5.2 サンプル精度の位相計算・Sync Reset・Swing・Micro-timing Shift

1オーディオブロック（サンプル数 $N$, サンプルレート $f_s$, テンポ $\text{BPM}$）において、1サンプルあたりの進行拍数は：
$$\Delta b = \frac{\text{BPM}}{60.0 \times f_s}$$

サンプルオフセット $n \in [0, N)$ における絶対拍位置を $b(n) = b_0 + n \cdot \Delta b$ とする。

#### 1. Sync Reset（小節同期リセット）
`SyncReset` が `K Bars` ($K \in \{1, 2, 4, 8, 16\}$) のとき、リセット周期拍数は $B_{\text{reset}} = K \cdot B_{\text{bar}}$ である（`Free` のときは $B_{\text{reset}} = \infty$）。

#### 2. ゼロレイテンシ Micro-timing Shift と Swing の統合タイミングモデル
レーンの `micro_shift` を $\sigma \in [-0.50, +0.50]$（ステップ比）、`swing` を $\omega \in [0.0, 0.75]$（ステップ比）とする。

`Sync Reset` サイクル（開始拍 $b_{\text{cycle\_start}}$）内でのパルス番号 $p \in \{0, 1, 2, \dots\}$ の**理想発音拍時刻** $T(p)$ は次式で定義される：
$$\text{swing\_offset}(p) = \begin{cases} 0.0 & (p \bmod 2 == 0 : \text{奇数番目＝表拍}) \\ \omega & (p \bmod 2 == 1 : \text{偶数番目＝裏拍}) \end{cases}$$
$$T(p) = b_{\text{cycle\_start}} + \big(p + \text{swing\_offset}(p) + \sigma\big) \cdot \text{step\_beats}$$

* **負のシフト ($\sigma < 0$) 時のトランスポート開始エッジ処理**:
  再生開始直後（$b_0 \approx 0.0, p = 0$）において $T(0) < b_0$ となった場合は、過去の時刻へは遡れないため再生開始直後のサンプル `offset = 0` で即座に $p=0$ を発火させ、$p=1$ 以降は本来の前ノリ時刻 $T(1) = (1 + \omega + \sigma)\cdot\text{step\_beats}$ で正確に先行発火させる。2周目以降の `Sync Reset` 境界 $b_{\text{cycle\_start}} = m \cdot B_{\text{reset}}$ ($m \ge 1$) では連続再生中であるため、小節線の $|\sigma| \cdot \text{step\_beats}$ 手前で正確にリセット後の先頭ステップが前ノリ発火する。
* **実効ステップ間隔（IOI: Inter-Onset Interval）**:
  Swing 適用時は表拍と裏拍の長さが非対称になるため、パルス $p$ のゲート長計算基準となる実効ステップ長 $\text{IOI}(p)$ は次パルスまでの実時間差を用いる：
  $$\text{IOI}(p) = T(p + 1) - T(p) = \begin{cases} (1.0 + \omega) \cdot \text{step\_beats} & (p \bmod 2 == 0) \\ (1.0 - \omega) \cdot \text{step\_beats} & (p \bmod 2 == 1) \end{cases}$$
  これにより、強い Swing をかけても `Gate = 100%` のノートが次の裏拍／表拍に食い込んで二重発音する不具合を防止し、`TIE` 時は正確に次パルス発音サンプルまで隙間なく連結される。

#### 3. DAW ループ再生・シーク時の PPQ ジャンプ（不連続点）検知と状態リセット
Ableton Live 等でループ区間を折り返した瞬間やユーザーがタイムラインをシークした際、`playing == true` のまま `pos_beats`（VST3 の `projectTimeMusic` / PPQ 位置）が後方へ大きく巻き戻る（または前方へ不連続ジャンプする）。この不連続点を放置すると、折り返し直前に発音したノートの `NoteOff` 消失（音残り）や `TIE` 状態の不正持ち越し、位相破綻が発生するため、以下の検知・リセット機構を必須実装とする。

* **PPQ ジャンプ判定条件**:
  エンジンは前ブロック終端の期待拍位置 $b_{\text{expected}} = b_{\text{prev}} + N_{\text{prev}} \cdot \Delta b_{\text{prev}}$ を保持し、現ブロック先頭の `pos_beats` ($b_0$) と比較する。以下のいずれかを満たした場合に **PPQ ジャンプ発生** と判定する：
  1. **後方巻き戻り（ループ折り返し・巻き戻し）**:
     $$b_0 < b_{\text{expected}} - \epsilon_{\text{back}} \quad (\epsilon_{\text{back}} = 10^{-4}\text{ beats})$$
     （浮動小数点丸め誤差を許容しつつ、あらゆる長さのループ折り返しを確実に捕捉する）
  2. **前方不連続ジャンプ（前方シーク）**:
     $$b_0 > b_{\text{expected}} + \max(4.0 \cdot N \cdot \Delta b,\ 0.05\text{ beats})$$
     （急激なテンポオートメーションによる自然な拍進行増分は誤検知せず、手動シークのみを捕捉する）

* **PPQ ジャンプ検知時の即時リセット手順（ブロック先頭 `timing = 0` で実行）**:
  1. **全レーン即時 NoteOff 送出**: 全 8 レーンを走査し、`ActiveVoice` が存在する（発音中または `TIE` 保持中）場合は、記録されている発音当時の `(active.channel, active.note)` に対して即座に `NoteOff`（`timing = 0`）を送出し、`ActiveVoice = None` にクリアする。
  2. **予約キュー・履歴のフラッシュ**: 全レーンの未発火 `PendingRatchets`（連打予約）およびレーン間ロジック用の直近発音サンプル履歴（`last_fire_sample`）をクリアし、折り返し前の残響トリガーがループ先頭（1拍目）を誤って排他／ダッキングすることを防ぐ。
  3. **位相アンカーの再同期**:
     * `SyncReset` が `1〜16 Bars` の場合：新しい $b_0$ を基準にパルス位置を再計算し、ループ先頭ステップから正確に発火させる。
     * `SyncReset` が `Free` の場合：ポリメーターの累積ステップ進行カウンタ（ズレ続ける周期性）は維持したまま、サブステップの端数拍位相のみを新しい $b_0$ のグリッドへ再アンカーする（これにより Ableton の4小節ループ再生中でも `Free` ポリメーターが途切れず展開し続け、かつビートグリッドから位相ズレしない）。

#### 4. 再生中のクロック分周・ステップ長変更時の位相再アンカー
`SyncReset::Free` モードで再生中に `ClockDivision`（例：`×1` → `÷4`、または `÷4` → `×1`）やポリリズムの窓長を変更すると、1ステップあたりの拍数 `step_beats` が動的に変化する。このとき既存のグリッドパルス番号 `free_next_grid_pulse` に新しい `step_beats` をそのまま掛けると、遅くした場合は数小節先の拍まで発音が停止（ストール）し、速くした場合は過去分のパルスが一気に連打（バースト）する問題が生じる。

これを防ぐため、各レーンは直前ブロックの `prev_step_beats` を保持し、$|step\_beats - prev\_step\_beats| > 10^{-9}$ を検知した瞬間に以下の再アンカーを実行する：
* `free_seq_counter`（パターン内の歩進位置）は維持したまま、現在の DAW 拍位置 $b_0$ 以上の最も近い新グリッドパルス番号 $p_{\text{next}}$ へ `free_next_grid_pulse` を再計算する。
* `SyncReset::Bars(K)` モード時も `last_fired_key = None` をクリアし、旧分周比の `(cycle, p)` キーとの衝突を防ぐ。

### 5.3 再生方向（Play Direction）ステップウォーカー

パルス番号 $p \ge 0$（サイクル先頭からの累積パルス数）に対する再生ステップインデックス $s(p) \in [s_{\text{min}}, s_{\text{max}}]$ とループ周回数 $c(p)$（`Ratio A:B` 条件判定用）を以下の通り算出する。

1. **`Forward`（順再生）**:
   $$s(p) = s_{\text{min}} + (p \bmod L), \quad c(p) = \lfloor p / L \rfloor$$
2. **`Reverse`（逆再生）**:
   $$s(p) = s_{\text{max}} - (p \bmod L), \quad c(p) = \lfloor p / L \rfloor$$
3. **`Pendulum`（往復・端ステップ反復なし）**:
   $L = 1$ のときは $s_{\text{min}}$。$L \ge 2$ のとき周期 $P = 2L - 2, \ k = p \bmod P$：
   $$s(p) = \begin{cases} s_{\text{min}} + k & (k < L) \\ s_{\text{max}} - (k - L + 1) & (k \ge L) \end{cases}, \quad c(p) = \lfloor p / P \rfloor$$
4. **`PendulumRepeat`（往復・端ステップ反復あり）**:
   周期 $P = 2L, \ k = p \bmod P$：
   $$s(p) = \begin{cases} s_{\text{min}} + k & (k < L) \\ s_{\text{max}} - (k - L) & (k \ge L) \end{cases}, \quad c(p) = \lfloor p / P \rfloor$$
5. **`Random`（範囲内一様ランダム）**:
   レーン固有の `Xoshiro128PlusPlus` PRNG により $s_{\text{min}} + \text{prng.next\_bounded}(L)$ を選出。$c(p) = \lfloor p / L \rfloor$。
6. **`Brownian`（現在位置から $\pm 1$ ステップの酔歩移動）**:
   トランスポート開始時および `Sync Reset` 時に `walker_pos = s_min` へ初期化。以降はパルスごとに `prng.next_bool()` で $\Delta \in \{-1, +1\}$ を等確率選択し、窓 $[s_{\text{min}}, s_{\text{max}}]$ 内でラップアラウンド移動する：
   $$\text{offset} = (\text{walker\_pos} - s_{\text{min}} + \Delta) \bmod L \quad (\text{Euclidean modulo})$$
   $$\text{walker\_pos} = s_{\text{min}} + \text{offset}$$

> **DAWシーク追従性**: 決定論的モード（`Forward`, `Reverse`, `Pendulum`, `PendulumRepeat`）は累積パルス番号 $p$ の閉形式関数であるため、DAW 上の任意の小節位置へジャンプ（シーク）しても即座に正しいポリメーター位相から再生される。

### 5.4 スケール・クオンタイズ設計

各スケールは 1オクターブ内の半音オフセット配列（固定長スライス `&'static [u8]`）として定義する。

| スケール名 | 構成音数 $M$ | 半音インターバル配列 |
| :--- | :---: | :--- |
| `Chromatic` | 12 | `[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]` |
| `Major` | 7 | `[0, 2, 4, 5, 7, 9, 11]` |
| `NaturalMinor` | 7 | `[0, 2, 3, 5, 7, 8, 10]` |
| `HarmonicMinor` | 7 | `[0, 2, 3, 5, 7, 8, 11]` |
| `Dorian` | 7 | `[0, 2, 3, 5, 7, 9, 10]` |
| `Phrygian` | 7 | `[0, 1, 3, 5, 7, 8, 10]` |
| `Lydian` | 7 | `[0, 2, 4, 6, 7, 9, 11]` |
| `Mixolydian` | 7 | `[0, 2, 4, 5, 7, 9, 10]` |
| `Locrian` | 7 | `[0, 1, 3, 5, 6, 8, 10]` |
| `MinorPentatonic` | 5 | `[0, 3, 5, 7, 10]` |
| `MajorPentatonic` | 5 | `[0, 2, 4, 7, 9]` |
| `Hirajoshi`（平調子） | 5 | `[0, 2, 3, 7, 8]` |
| `InSen`（陰旋法） | 5 | `[0, 1, 5, 7, 10]` |
| `WholeTone` | 6 | `[0, 2, 4, 6, 8, 10]` |
| `Diminished` | 8 | `[0, 1, 3, 4, 6, 7, 9, 10]` |

#### ノート番号算出アルゴリズム (`compute_midi_note`)
* **`Drum Mode`**: `lane.root_note` (`0..=127`) をそのまま返す（ステップの `pitch_offset` とグローバルスケールを無視）。
* **`Synth Mode`**:
  1. `Scale == Chromatic` の場合: `(lane.root_note as i32 + step.pitch_offset as i32).clamp(0, 127) as u8`
  2. `Scale != Chromatic` かつ `ScaleQuantizeMode::Degree`（度数モード）の場合:
     * まず `lane.root_note` を `root_key` 基準で直近下方のスケール構成音 $(oct_0, deg_0)$ に正規化する。
     * 総度数 $d = deg_0 + \text{step.pitch\_offset}$ に対し、ユークリッド除算でオクターブ変位 $\Delta oct = d \ \text{div\_euclid}\ M$ とスケール内インデックス $idx = d \ \text{rem\_euclid}\ M$ を求め、最終ノートを算出して `0..=127` にクランプする。
  3. `Scale != Chromatic` かつ `ScaleQuantizeMode::SemitoneSnap`（半音スナップモード）の場合:
     * `raw = lane.root_note as i32 + step.pitch_offset as i32` を計算し、`root_key` からの相対半音 `(raw - root_key).rem_euclid(12)` 以下の最大スケール構成音へフロア・スナップする。

### 5.5 TIE / Legato（スライド）とボイス状態遷移マシン

各レーンは単音（Monophonic per lane）のアクティブボイス状態 `ActiveVoice` を保持する（複数和音が必要な場合は複数レーンに同一 MIDI Ch を割り当てることでポリフォニック駆動が可能）。

```rust
#[derive(Clone, Copy, Debug)]
pub struct ActiveVoice {
    pub channel: u8,          // NoteOn を送出した時点のチャンネル (0..=15)
    pub note: u8,             // NoteOn を送出した時点のノート番号 (0..=127)
    pub off_sample_abs: u64,  // 予定されている NoteOff の絶対サンプル時刻
    pub tied_hold: bool,      // 次ステップの TIE 判定待ちのためステップ終端まで保持中か
}
```

#### TIE / Legato イベント送出順序規約（重要）
1. **通常の `ON` ステップ発火時**:
   * 既存 `ActiveVoice` が残っていれば、新ノートの `NoteOn` 直前（同サンプルオフセット）に旧ノートの `NoteOff` を送出してクリーンに再トリガーする。
   * 次ステップが `TIE` である可能性に備え、`gate_pct == 100` の場合または決定論的先読みで次ステップが `TIE` の場合は、`off_sample_abs` を次パルス境界サンプルに設定し `tied_hold = true` とする。
2. **`TIE` ステップ到達時**:
   * **直前に `ActiveVoice` が存在しない場合**（前ステップが `OFF` または確率スキップだった場合）：何も発音しない（無音維持）。
   * **直前に `ActiveVoice` が存在し、新ノート番号 `new_note == active.note` の場合**（同音タイ）：
     * `NoteOff` も `NoteOn` も送出せず、`active.off_sample_abs` を当該 `TIE` ステップのゲート終了サンプルまで延長する。
   * **直前に `ActiveVoice` が存在し、`new_note != active.note` の場合**（異音レガート／303系グライド）：
     * 同一サンプルオフセット `timing` において、**必ず ① 新ノートの `NoteOn(ch, new_note, vel)` を先に送出し、直後に ② 旧ノートの `NoteOff(active.ch, active.note, 0)` を送出する**。この重なり順（Overlap Legato）により、外部ハードウェア／ソフトシンセの Legato / Portamento エンベロープが途切れずにスライドする。
3. **Hanging Note（鳴りっぱなし）完全防止規約**:
   * DAW 停止時（`was_playing && !is_playing`）
   * **DAW ループ折り返し・シークによる PPQ ジャンプ検知時**（5.2.3 項の不連続判定）
   * レーンが Mute された瞬間、または他レーンの Solo により非発音状態へ遷移した瞬間
   * 発音中にレーンの出力 `MIDI Channel` が変更された瞬間
   * `Sync Reset` 発生時（非TIE境界）
   これらの遷移を検知したブロックの先頭（`timing = 0`）で、`ActiveVoice` に記録されている **`active.channel` と `active.note`（現在のパラメータ値ではなく発音当時の値）** に対して即座に `NoteOff` を発行し、予約中のラチェットキューも破棄する。

### 5.6 Ratchet（連打）とベロシティ減衰カーブ

ステップが発音確定し、`ratchet_count` $R \in \{2, 3, 4\}$（`TIE` 以外の `ON` ステップ）の場合、実効ステップ長 $\text{IOI}$ を $R$ 等分して固定長リング／配列 `PendingRatchets`（各レーン最大 8 要素）へ予約する。

サブトリガー $r \in \{0, 1, \dots, R-1\}$ について（基準ベロシティ $V_0$, カーブ係数 $d = \text{ratchet\_decay} / 100.0 \in [-1.0, +1.0]$）：
* **発音拍時刻**: $t_r = T(p) + r \cdot \frac{\text{IOI}(p)}{R}$
* **ゲート持続拍**: $g_r = \frac{\text{IOI}(p)}{R} \cdot \min\!\left(\frac{\text{gate\_pct}}{100.0}, 0.95\right)$（再トリガーを確実に認識させるため最大 95% で一旦 NoteOff を挟む）
* **ベロシティ算出式**:
  $$V_r = \begin{cases} \text{round}\!\left(V_0 \cdot \left(1.0 - d \cdot \frac{r}{R}\right)\right) & (d \ge 0 : \text{減衰 Decay}) \\ \text{round}\!\left(V_0 \cdot \left(1.0 - |d| \cdot \frac{R - 1 - r}{R}\right)\right) & (d < 0 : \text{クレッシェンド Ramp Up}) \end{cases}$$
  （最終値を `1..=127` にクランプ）

### 5.7 ユークリッドリズム生成（スタック完結型 Bjorklund アルゴリズム）

UI で `Generate` 押下時またはユークリッドパラメータ変更時に、ヒープを一切使わず `[u8; 32]` 固定配列上で正規の Bjorklund パターン $E(k, n)$ を生成し、`rot` ステップ分右ローテーションして対象レーンの `[s_min .. s_min + n]` に書き込む。

```rust
/// ヒープ確保ゼロの正規 Bjorklund アルゴリズム + ローテーション
pub fn generate_euclidean(steps: usize, pulses: usize, rotation: usize) -> [bool; MAX_STEPS] {
    let mut out = [false; MAX_STEPS];
    let n = steps.clamp(1, MAX_STEPS);
    let k = pulses.min(n);
    if k == 0 {
        return out;
    }
    if k == n {
        for i in 0..n { out[i] = true; }
        return out;
    }

    // スタック上の固定長グループ配列 (最大32グループ × 最大32要素 = 1,024 bytes)
    let mut groups = [[false; MAX_STEPS]; MAX_STEPS];
    let mut lengths = [0usize; MAX_STEPS];
    for i in 0..n {
        groups[i][0] = i < k;
        lengths[i] = 1;
    }

    let mut head_count = k;
    let mut rem_count = n - k;

    while rem_count > 1 {
        let append_count = head_count.min(rem_count);
        for i in 0..append_count {
            let src_idx = head_count + rem_count - 1 - i;
            let src_len = lengths[src_idx];
            let dst_len = lengths[i];
            for j in 0..src_len {
                groups[i][dst_len + j] = groups[src_idx][j];
            }
            lengths[i] += src_len;
        }
        if head_count <= rem_count {
            rem_count -= head_count;
        } else {
            let new_rem = head_count - rem_count;
            head_count = rem_count;
            rem_count = new_rem;
        }
    }

    // フラット展開 + ローテーション適用
    let mut flat = [false; MAX_STEPS];
    let mut pos = 0;
    for g in 0..(head_count + rem_count) {
        for j in 0..lengths[g] {
            flat[pos] = groups[g][j];
            pos += 1;
        }
    }
    let rot = rotation % n;
    for i in 0..n {
        out[(i + rot) % n] = flat[i];
    }
    out
}
```
> **仕様**: ユークリッド適用時は、対象範囲の `StepData::state` を `On` / `Off` に更新し（`TIE` 以外の既存ステップの `velocity`, `pitch_offset`, `probability` 等は保持する非破壊モードを標準とする）、レーンの `end_step` を `start_step + steps - 1` に自動同期する。

### 5.8 2パス・ブロック処理とレーン間ロジック（Inter-Lane Conditions）

Lane 1 が Lane 5 を参照する場合や、マイクロタイミングシフトで数ミリ秒前後した同時発音を正確に判定するため、`SequencerEngine::process_block()` は **2パス方式** で動作する。

```mermaid
sequenceDiagram
    participant Host as ProcessContext
    participant P1 as Pass 1: Candidate Generator
    participant IL as Pass 2: Inter-Lane Resolver
    participant VM as VoiceManager & CC Engine
    participant Out as FixedEventBuffer (sorted)

    Host->>P1: Transport & Block [0..num_samples)
    loop Lane 0..8
        P1->>P1: NoteOff 期限到来チェック・パルス境界検出
        P1->>P1: Probability / TrigCondition 評価（発音成否を確定）
        P1->>P1: TriggerCandidate 配列へ登録 & last_fire_sample 更新
    end
    P1->>IL: 全8レーンの確定 TriggerCandidate 一覧
    loop Lane 0..8
        IL->>IL: Source Lane の同時発音窓 (±10ms) および Gate 活性判定
        IL->>IL: Exclude なら候補破棄 / Duck なら Velocity 減衰
    end
    IL->>VM: 解決済みノートトリガー群
    VM->>Out: NoteOn / NoteOff 生成 (TIE順序保証)
    VM->>Out: CC Modulator イベント生成 (Step / S&H / Smooth)
    Out->>Out: sample_offset 昇順挿入ソート (安定ソート)
    Out->>Host: context.send_event(...)
```

#### 同時発音判定窓（Coincidence Window）
ポリメーターやグルーヴシフトにより、基準レーン（例：Kick）と対象レーン（例：Bass / Hat）の発音サンプルがわずかにズレていても音楽的な「同タイミング」として機能させるため、以下の条件で基準レーン $S$ の発音活性を判定する：
1. **同一ブロック内近接判定**: $|t_{\text{target}} - t_{\text{source}}| \le W_{\text{coinc}}$（同時判定窓 $W_{\text{coinc}} = \text{round}(0.012 \times f_s)$ ≒ **±12 ms**）、または
2. **先行ブロックからのアクティブゲート判定**: 基準レーン $S$ の直近発音から経過サンプルが $W_{\text{coinc}}$ 以内（`Exclude` 時）、あるいは基準レーン $S$ のノートゲートが現在発音継続中（`Duck` 時）。

* **`Exclude`（排他スキップ）**: 条件成立時、対象レーンの当該トリガー（および付随ラチェット）をスキップする。
* **`Duck`（ベロシティ減衰）**: 条件成立時、減衰率 $\alpha = \text{inter\_duck\_amt} / 100.0$ を用いて対象ベロシティを $V' = \max(1, \text{round}(V \cdot (1.0 - \alpha)))$ に減衰させる。
* **循環参照の安全性**: Lane A ↔ Lane B が相互に `Exclude` を設定した場合のデッドロック／不定動作を防ぐため、Pass 1 の生トリガー有無を参照し、相互同時成立時はレーン番号が小さい方（上位トラック）を優先発音させる決定論的ルールとする。

### 5.9 ポリメーター CC モジュレーター

各レーンに付属する CC モジュレーターは、ノート側と同じ `MIDI Channel` 上へ `NoteEvent::MidiCC` を送出するが、**独自の `cc_start_step`, `cc_end_step`, `cc_clock_div`** によってノートとは異なる周期（例：16ステップのシンセフレーズに対し、7ステップ周期や `÷3` 周期でフィルターカットオフ CC#74 を変調）で動作する。

* **`nih-plug` 正規化値への変換**: `nih-plug` の `NoteEvent::MidiCC { timing, voice_id: None, channel, cc, value }` の `value` は `0.0..=1.0` (`f32`) であるため、`u7_val as f32 / 127.0` で正規化して出力する。
* **3つのステップ補間・生成モード**:
  1. **`Step`（固定値）**: CC ステップ境界サンプルでのみ `value / 127.0` を1回送出。
  2. **`Sample & Hold`（S&H ランダム）**: CC ステップ境界到達時に `base_value ± prng.range(rand_depth)`（`0..=127` クランプ）をサンプルして保持・1回送出。
  3. **`Smooth`（スムーズ補間）**: 現在ステップの到達値 $y_0 \in [0, 1]$ から次ステップ目標値 $y_1 \in [0, 1]$（次ステップが S&H の場合は境界時点で事前サンプルした次目標値）へ向かい、ステップ進行位相 $\phi \in [0.0, 1.0)$ に応じて補間する：
     * `Linear`: $y(\phi) = y_0 + (y_1 - y_0)\phi$
     * `SmoothCosine`: $y(\phi) = y_0 + (y_1 - y_0) \cdot \frac{1 - \cos(\pi \phi)}{2}$
     * **イベント間引き（Throttling）**: ホストのイベントバス飽和を防ぐため、`CC_SMOOTH_INTERVAL_SAMPLES`（64サンプル）間隔ごとに評価し、かつ前回送出値との差が $|y - y_{\text{last}}| \ge \frac{1.0}{256.0}$ 以上変化したときのみ `NoteEvent::MidiCC` を発行する。

### 5.10 Standard MIDI File (`.mid`) オフライン書き出し設計（Ableton Live 向け）

外部 MIDI クレートに依存しない純粋 Rust の SMF（Standard MIDI File）エンコーダを `src/midi_export.rs` に実装する。

* **リアルタイム安全性の確保**: 書き出し処理はすべて **UI スレッド上** で独立した一時 `SequencerEngine` インスタンスを動かしてオフラインレンダリングする（`48 kHz`, `256` サンプルブロック, `480 PPQ`）。オーディオスレッドの再生・ロックフリー制約には一切干渉しない。
* **完全再現性**: ライブ再生と同一の `SequencerEngine::process_block()` を通すため、Polymeter / Polyrhythm / Swing / Micro-timing Shift / Scale Quantize / TIE・Legato / Ratchet / Probability・TrigCondition / Inter-Lane Exclude・Duck / MIDI CC モジュレーションの全結果が `.mid` へ正確に焼き込まれる。
* **Ableton Live 向け 3 モード × 小節数選択（`1 / 2 / 4 / 8 / 16 Bars`）**:
  1. **`Track X Only`（Format 0・単一トラック）**: 選択レーンのみを出力。Ableton の単一 MIDI トラックへそのままドロップしてクリップ化可能。
  2. **`All Tracks Merged`（Format 0・全発音レーン統合）**: 全発音レーンを1トラックに統合。Ableton Drum Rack トラックへのドロップに最適。
  3. **`All Tracks Multi-Ch`（Format 1・マルチトラック）**: Tempo メタトラック＋MIDI チャンネル別の複数トラックとして出力。Ableton のアレンジメント／セッションへドロップすると複数トラックへ自動展開される。
* **クリップ終端の音残り防止**: 書き出し長（`total_ticks = bars * 4 * 480`）到達時点で未クローズのノートが残っている場合、全チャンネルを走査して `total_ticks` に `NoteOff` を補完し、DAW 上でシームレスにループ再生できる `.mid` を生成する。
* **出力先とフォルダ連携**: ホスト DAW の UI スレッドをブロッキング・ファイルダイアログでフリーズさせないため、`~/Music/PolySick_Exports/` へタイムスタンプ付きファイル名で即座に書き出し、メニュー内の `Open Export Folder`（Windows: `explorer.exe` / macOS: `open`）からワンクリックで開いて DAW へドラッグ＆ドロップできる導線とする。

---

## 6. GUI / UX 詳細設計（`nih_plug_egui` / `egui v0.31`）

### 6.1 ウィンドウ仕様とリサイズ可能レイアウト
* **初期解像度**: `1180 × 680 px`（`EguiState::from_size(1180, 680)`、リサイズ対応）
* **ドラッグ高さ調整付き 3 ペイン構成**:
  * **Top Bar**（固定 `46px`）: グローバル設定（Sync Reset, Root Key, Scale, Degree/Snap, FILL, Copy/Paste/Clear/Rand, `Export MIDI` メニュー）。
  * **Bottom Panel（Editor / Inspector）**: `egui::TopBottomPanel::bottom("lower_panel").resizable(true).default_height(245.0).height_range(150.0..=440.0)` により、境界スプリッタを上下ドラッグしてユーザー自身が自由に高さ配分を調整可能。
  * **Central Panel（8×32 マトリクス）**: 残り領域を `8` トラック分で厳密均等配分（余白・スペーシング込みで自動計算し、下部パネルとの隙間をゼロに保つ。極小ウィンドウ時は `ScrollArea` で安全にクリッピング）。
* **配色設計（ダーク・モジュラーテーマ）**:
  * 背景ベース: `#121417` / パネル背景: `#1A1D23` / グリッド非活性セル: `#252A34` / 窓外セル: 透明度 `25%`
  * レーン識別アクセントカラー（Tracks 1〜8）:
    1. Coral Red (`#FF595E`), 2. Amber Orange (`#FF924C`), 3. Golden Yellow (`#FFCA3A`), 4. Lime Green (`#8AC926`), 5. Mint Cyan (`#36CFC9`), 6. Sky Blue (`#1982C4`), 7. Iris Purple (`#6A4C93`), 8. Magenta Pink (`#E056FD`)

### 6.2 画面レイアウト構成図

```text
+--------------------------------------------------------------------------------------------------+
| [POLYSICK]  ● 124.0 BPM | Bar 3.2   Sync:[ 4 Bars v ]   Key:[ C v ] Scale:[ Hirajoshi v ] [Deg]  |
|                                                         [ FILL ]  [Copy] [Paste] [Rand] [Preset] |
+--------------------------------------------------------------------------------------------------+
| TRACK CONTROLS (Left)            | 8 x 32 POLYMETER MATRIX OVERVIEW (Right)                      |
|----------------------------------|---------------------------------------------------------------|
| [1] [M][S] DRM Ch1  C1  x1   ->  | [■][ ][ ][ ][■][ ][ ][ ][■][ ][ ][ ][■][ ][ ][ ] |░░░░░░░░░░░ |
| [2] [M][S] DRM Ch1  D1  x1   ->  | [ ][ ][ ][ ][■][ ][ ][ ][ ][ ][ ][ ][■][ ][■][ ] |░░░░░░░░░░░ |
| [3] [M][S] DRM Ch1  F#1 x1.5 ->  | [■][ ][■][■][ ][■][■]░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ |
| [4] [M][S] DRM Ch1  A#1 /2   <>  | [ ][ ][■][ ][ ]░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ |
|>[5]<[M][S] SYN Ch2  C2  x1   ->  | [■][■══■][ ][■][ ][■][ ][■][ ][■══■][ ]░░░░░░░░░░░░░░░░░░░░░░ |
| [6] [M][S] SYN Ch3  C3  PR:7 ->  | [■][ ][■][ ][■][ ][■]░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ |
| [7] [M][S] SYN Ch4  G3  /3   ?   | [■][ ][ ][■][ ][ ][■][ ][ ][■][ ]░░░░░░░░░░░░░░░░░░░░░░░░░░░░ |
| [8] [M][S] SYN Ch5  C4  /4   ~   | [■][ ][ ][ ][■]░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ |
+--------------------------------------------------------------------------------------------------+
| SELECTED LANE [Track 5] BAR EDITOR                  | LANE INSPECTOR [Track 5]                   |
| Tabs: [Velocity] [*Pitch*] [Gate] [Prob/Cond] [Rat] | +----------------------------------------+ |
|       [CC Mod]                                      | | Groove: Swing [ 18% ]  Shift [ +6% ]   | |
| +-------------------------------------------------+ | | Mode: (•) Polymeter  ( ) Polyrhythm    | |
| |   +14 |        ██                               | | +----------------------------------------+ |
| |    +7 |  ██    ██          ██                   | | | Euclidean Generator                    | |
| |     0 +──██────██────██────██────██────██───────┤ | | Steps:[ 13 ] Pulses:[ 5 ] Rot:[ 2 ]    | |
| |    -7 |              ██                ██       | | |                  [ Apply to Track 5 ]  | |
| |   -14 |                                         | | +----------------------------------------+ |
| |        1  2  3  4  5  6  7  8  9 10 11 12 13... | | | Inter-Lane: Src[ Trk 1 ] Mode[ Duck ]  | |
| |        C2 G2 G2 C2 A#1 G2 C2 ... (Note Preview) | | | Duck Amount: [ 65% ]                   | |
| +-------------------------------------------------+ | +----------------------------------------+ |
|                                                     | | CC Mod: [x] CC#74  Div[/3]  Len[1..7]  | |
+-----------------------------------------------------+--------------------------------------------+
```

### 6.3 カスタム `egui` ウィジェット操作仕様

1. **8×32 マトリクスグリッド（`MatrixGridWidget`）**:
   * **固定幅トラックコントロール欄（`382px`）**: 全8行のステップ列と上部のステップ番号（`1, 5, 9, ...`）がピクセル単位で整列するよう固定幅コンテナ内に `Mute/Solo`, `DRM/SYN`, `Ch`, `Root`, `Div`, `Dir`, および **`S`（Start `1〜32`）/ `E`（End `1〜32`）のドラッグ数値コントロール**を配置する。
   * **左クリック＆ドラッグ**: 最初にクリックしたセルの反転状態（`Off → On` または `On/Tie → Off`）をドラッグ通過セルへ連続ペイントする。
   * **右クリック（または `Shift + 左クリック`）**: `Tie`（`══` 連結ブリッジバー表示）をトグルする。
   * **ループ窓ドラッグハンドル＆ワンクリック設定**: 各レーン行のループ枠の左端・右端にアクセントカラーのハンドルを描画し、端から `6px` 以内をホバーすると水平リサイズカーソルを表示して左右ドラッグで `start_step` / `end_step` を伸縮可能にする。さらに **`Ctrl + クリック`（または中クリック）で即座に `End Step` 設定**、**`Alt + クリック` で即座に `Start Step` 設定**ができる。
   * **行クリック**: 対象レーンを選択状態（`selected_lane: usize`）にし、下部の詳細バーエディタおよびインスペクタの表示対象を切り替える。
   * **リアルタイムプレイヘッド**: `UiFeedbackState::active_step[lane]` のセルに高輝度白枠を描画し、`trig_counter[lane]` 更新時にアクセントカラーのグロー減衰アニメーションを適用する（`ctx.request_repaint()` により再生中は連続再描画）。

2. **一括ドラッグ描画バーエディタ（`BarGraphEditor`）**:
   * **高速マウス移動時の線形補間**: マウスを素早く横に振った際にフレーム間でステップが飛び飛びにならないよう、前フレームのドラッグ位置 `(prev_step, prev_val)` と現在フレームの位置 `(curr_step, curr_val)` の間にある全ステップを線形補間して `AtomicU64` を更新する。
   * **右クリック／ダブルクリック**: 当該ステップの編集対象項目のみをデフォルト値（`Velocity=100`, `Pitch=0`, `Gate=50%`, `Prob=100%`, `Ratchet=1`）にリセットする。
   * **Pitch タブの音楽的補助表示**: Synth Mode 時は各バーの下またはホバーツールチップに、現在のグローバルスケール適用後の**実出力ノート名（例：`D#3`, `G2`）**をリアルタイム表示する。
   * **Prob/Cond タブ**: 下部クリックで `TrigCondition`（`Prob%`, `1:2`, `2:2`, `1:4`..`4:4`, `Fill`, `!Fill`, `1st`, `!1st`）をポップアップまたはホイールで切替、`Prob%` 選択時はバー高さドラッグで `0〜100%` を編集する。
   * **Ratchet タブ**: バー上段ドラッグで連打数 `1〜4`（分割ブロック表示）、`Shift + ドラッグ`（または横スライダー）で減衰カーブ `-100%〜+100%` を編集する。

3. **ユーティリティ＆プリセット管理（Phase 4 統合）**:
   * **Lane Copy / Paste / Clear / Randomize**: UI スレッド上で `SharedSequencerState` と `ParamSetter` を一括更新する（`ParamSetter::begin_set_parameter` → `set_parameter` → `end_set_parameter` を遵守し、DAW の Undo 履歴とオートメーション記録に対応する）。
   * **独自プリセット保存／読込**: DAW プロジェクト保存とは別に、任意の `.polysick.json` ファイルとしてパターン＋全パラメータをエクスポート／インポート可能にする（UI スレッド上でのみファイルダイアログ・I/Oを実行）。

---

## 7. フェーズ別実装ロードマップと完了基準

[Spec_ja.md](file:///C:/Users/rift/src/PolySick/docs/Spec_ja.md) 第3章の4フェーズ計画に対し、手戻り（リファクタリング破綻）を起こさないための段階的構築手順を以下に定義する。

### Phase 1: MVP（基本ポリメーターエンジン）
* **実装対象**:
  * `Cargo.toml`, `xtask`, `lib.rs`（Ableton Live 互換のダミーステレオ出力＋`Instrument` VST3定義）。
  * `state.rs`（将来の拡張を見据え 8×32 `AtomicU64` 構造と `PersistentField` をこの時点で完成させる。初期 `end_step = 16`）。
  * `params.rs`（レーン別 `Mute/Solo`, `MIDI Ch`, `Root Note`, `Start/End`, `ClockDivision`, グローバル `Sync Reset`）。
  * `engine/`（`Polymeter` 位相計算、`Forward` 進行、サンプル精度の `NoteOn` / `NoteOff`、停止・Mute・DAWループPPQジャンプ時の Hanging Note 防止）。
  * `editor/`（トップバー最小構成＋8×16/32 マトリクス ON/OFF クリック＆プレイヘッド発光表示）。
* **検証基準**: `cargo xtask bundle polysick --release` で `.vst3` を生成し、Ableton Live の MIDI トラック上で 8 レーン異なるループ長・分周比のポリメーターがサンプル精度で鳴り続け、プロジェクト保存・再読込でパターンが完全復元されること。

### Phase 2: グルーヴ＆シンセ拡張
* **実装対象**:
  * UI マトリクスをフル 32 ステップ＋ループ窓ドラッグハンドルへ拡張。
  * `Drum / Synth` モード切替、`scale.rs`（全15スケール＋`Degree` / `SemitoneSnap` クオンタイズ）。
  * `voice.rs` の `TIE` / Overlap Legato（`NoteOn` 先行 → 旧 `NoteOff` 後続）実装。
  * `PlayDirection`（`Reverse`, `Pendulum`, `PendulumRepeat`, `Random`, `Brownian`）と `Swing (0..75%)` / `Micro-timing Shift (-50..+50%)`。
  * 下部ペイン `BarGraphEditor`（`Velocity`, `Pitch`, `Gate` の高速マウス補間付き一括ドラッグ編集）。
* **検証基準**: 303系ベースラインのスライド（TIE＋異音ピッチ）とスウィング／後ノリ・前ノリドラムがゼロレイテンシで噛み合うこと。

### Phase 3: ジェネレーティブ＆確率エンジン
* **実装対象**:
  * ステップ別 `Probability (0..100%)` および `TrigCondition`（`1:2`〜`8:8`, `1st`, `!1st`, `Fill`, `!Fill`, `Prev`, `!Prev`）＋グローバル `Fill` ボタン。
  * `Ratchet (1..4連打)` サブスケジューラと減衰／クレッシェンドベロシティカーブ。
  * `euclidean.rs` スタック完結型 Bjorklund アルゴリズムと Inspector の Euclidean パネル。
  * レーン別 `Polyrhythm` モード（指定拍スパンの $N$ 等分連符計算）。
* **検証基準**: 5連符・7連符ポリリズムとユークリッドリズム、条件付きトリガー、ラチェットロールを組み合わせた長尺の自動展開シーケンスが破綻なく動作すること。

### Phase 4: モジュレーション＆仕上げ
* **実装対象**:
  * `cc_mod.rs` ポリメーター MIDI CC モジュレーター（独立 `Start/End`・`ClockDiv`、`Step` / `S&H` / 64サンプル間引き `Smooth` 補間）と `BarGraphEditor` の CC タブ。
  * `inter_lane.rs` 2パス解決によるレーン間排他（`Exclude`）およびベロシティダッキング（`Duck`）。
  * レーン Copy / Paste / Clear / Randomize 機能、JSON プリセット保存・読込 UI、ビジュアルポリッシュ。
* **検証基準**: `assert_process_allocs` 有効状態で全機能同時駆動時にアロケーションゼロ・音切れゼロ・Hanging Note ゼロを達成すること。

---

## 8. テスト・検証計画

オーディオスレッドエンジン（`SequencerEngine`）は `nih-plug` の `ProcessContext` に直接依存させず、軽量な値構造体 `TransportSnapshot` と固定長出力バッファ `FixedEventBuffer` を受け取る純粋 Rust メソッドとして分離する。これにより DAW を起動せずとも `cargo test` でサンプル単位の自動テストを実行できる。

### 8.1 単体テスト項目（`cargo test`）

1. **`StepData` ビットパック往復テスト**:
   * 全フィールドの境界値（`pitch_offset = -24, 0, +24`, `ratchet_decay = -100, +100`, 全 `StepState`, 全 `TrigCondition`）において `StepData::from_u64(s.to_u64()) == s` が恒等成立すること。
2. **ポリメーター＆ポリリズム発音サンプル精度テスト**:
   * `48,000 Hz`, `120.0 BPM`（1拍 = `24,000 samples`、1/16音符 = `6,000 samples`）において、バッファサイズを `64`, `257`（素数サイズ）, `1024` と変化させても出力される `NoteOn` / `NoteOff` の累積サンプル位置が 1 サンプルの誤差もなく一致すること。
   * `Polyrhythm` モード（`1 Bar = 96,000 samples`, $L=5$ 連符および $L=7$ 連符）で小節境界サンプル `96,000` にて全レーンが再同期すること。
3. **TIE / Legato イベント順序テスト**:
   * Step 1 (`ON`, C2) → Step 2 (`TIE`, G2) 遷移サンプルにおいて、出力バッファ内のイベント順序が厳密に `[NoteOn(G2), NoteOff(C2)]` となり、途中に無音ギャップが生じないこと。
4. **Hanging Note 防止・DAW ループ PPQ ジャンプテスト**:
   * ノート発音中（Gate 未終了時点および `TIE` 継続中）に ① トランスポート停止、② **DAW ループ折り返しによる PPQ 巻き戻り（例：`pos_beats: 15.98 → 0.00`、`playing: true` 維持）**、③ 前方シークジャンプ、④ レーン Mute ON、⑤ 他レーン Solo ON、⑥ MIDI Ch 変更が発生した際、直後ブロックの `timing == 0` で発音当時の `(ch, note)` に対する `NoteOff` が必ず送出され、ループ先頭ステップが新規 `NoteOn` として正常に再トリガーされること。
5. **Bjorklund ユークリッドリズム検証**:
   * 代表的なユークリッドリズム $E(3,8) = \text{[1,0,0,1,0,0,1,0]}$、$E(5,8) = \text{[1,0,1,1,0,1,1,0]}$、$E(5,16)$ およびローテーション適用結果が理論値と完全一致すること。
6. **レーン間ロジック順序非依存テスト**:
   * Lane 1 が Lane 8 を `Exclude` / `Duck` 参照している逆順依存ケースで、同一サンプル発音時に正しく Lane 1 がスキップ／減衰されること。
7. **クロック分周変更時の非停止・非バーストテスト**:
   * `SyncReset::Free` で8拍再生した直後に `×1` → `÷4` へ変更してもストールせず次の4分音符拍で発音すること、および `÷4` → `×1` へ戻した際に過去分の連打バーストが発生しないこと。
8. **SMF MIDI 書き出しフォーマット検証テスト**:
   * `AllMerged`（Format 0・1トラック）および `AllMultiTrack`（Format 1・テンポトラック＋チャンネル別トラック）が有効な `MThd` / `MTrk` ヘッダとノートイベントを含むこと。
9. **リアルタイム安全性テスト**:
   * `nih_plug` の `assert_process_allocs` を有効化した状態で全8レーン（Ratchet×4 + Smooth CC + Inter-Lane + Random/Brownian）を連続処理し、ヒープアロケーションが 0 回であることを検証する。

### 8.2 ビルドコマンドリファレンス（Windows / macOS 環境）

```powershell
# 単体テスト実行
cargo test

# VST3 バンドルビルド（リリース最適化）
cargo xtask bundle polysick --release

# 出力先バンドルパス
# target/bundled/PolySick.vst3
```

### 8.3 CI/CD（GitHub Actions クロスプラットフォーム自動ビルド）
[.github/workflows/build-vst3.yml](file:///C:/Users/rift/src/PolySick/.github/workflows/build-vst3.yml) により、`main` / `master` へのプッシュ・PR・手動実行（`workflow_dispatch`）および `v*` タグプッシュ時に以下を自動実行する。すべてのサードパーティ Action（`uses:`）はサプライチェーンセキュリティのため 40 桁コミット SHA でピン留めする。

* **Windows (`windows-latest`)**: `cargo test` → `cargo xtask bundle polysick --release` → `PolySick-windows-x86_64-vst3.zip` 生成・Artifact 公開。
* **macOS (`macos-latest`)**: `cargo test` → `aarch64-apple-darwin` + `x86_64-apple-darwin` の両ターゲットをビルドし、`lipo` で Universal Binary を生成、`codesign --force --deep --sign -` でアドホック署名 → `ditto` で `PolySick-macos-universal-vst3.zip` 生成・Artifact 公開。
* **自動リリース (`v*` タグ)**: 両プラットフォームの成果物を添付した GitHub Release を自動作成する。
