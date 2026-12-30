//! 网页画布项目包里的工作台 JSON。画布组件会把节点和连线上的对象当作界面内容渲染，而任何网站都能请求导入，
//! 所以只认独立 Web 画布实际产出的节点与字段：逐项核对后重新序列化，不把原文写进工程。
//! 字段与 `apps/web/src/projectPackage.ts` 对应，改动时两边同改。
use crate::media::storage::mediaExtension;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Canvas {
    codaCanvas: bool,
    nextNodeSerial: u32,
    data: Counter,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    viewport: Viewport,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Counter {
    nextNodeSerial: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Viewport {
    x: f64,
    y: f64,
    zoom: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Node {
    id: String,
    #[serde(rename = "type")]
    kind: Kind,
    position: Position,
    style: Size,
    serial: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    colorIndex: Option<u8>,
    cardScale: f64,
    data: Data,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
enum Kind {
    #[serde(rename = "remote-textNode")]
    Text,
    #[serde(rename = "remote-imageNode")]
    Image,
    #[serde(rename = "remote-audioNode")]
    Audio,
    #[serde(rename = "remote-videoNode")]
    Video,
    #[serde(rename = "remote-imageGenerationNode")]
    ImageGeneration,
    #[serde(rename = "remote-audioGenerationNode")]
    AudioGeneration,
    #[serde(rename = "remote-videoGenerationNode")]
    VideoGeneration,
}

impl Kind {
    fn port(self) -> Port {
        match self {
            Self::Text => Port::Text,
            Self::Image | Self::ImageGeneration => Port::Image,
            Self::Audio | Self::AudioGeneration => Port::Audio,
            Self::Video | Self::VideoGeneration => Port::Video,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Port {
    Text,
    Image,
    Audio,
    Video,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Position {
    x: f64,
    y: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Size {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Data {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    outputs: BTreeMap<Port, Output>,
    // 图片与视频生成
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    promptModel: Option<Vec<Vec<Words>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ratio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generateAudio: Option<bool>,
    // 音乐生成
    #[serde(skip_serializing_if = "Option::is_none")]
    audioTab: Option<Tab>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musicMode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musicDraft: Option<Draft>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musicResult: Option<Songs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musicSelected: Option<u32>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "dataType", content = "value", deny_unknown_fields)]
enum Output {
    #[serde(rename = "STRING")]
    Text(String),
    #[serde(rename = "IMAGE")]
    Image(Media),
    #[serde(rename = "AUDIO")]
    Audio(Media),
    #[serde(rename = "VIDEO")]
    Video(Media),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Media {
    url: String,
    mimeType: String,
}

/// 提示词只有纯文本片段。输入框支持的自定义片段带 HTML，不接受。
#[derive(Deserialize, Serialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum Words {
    Write { text: String },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Tab {
    Music,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    op: Operation,
    mode: DraftMode,
    modelId: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    variantId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lyrics: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    negativeTags: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vocalGender: Option<Voice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instrumental: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Generate,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum DraftMode {
    Simple,
    Custom,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Voice {
    M,
    F,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Songs {
    Media { assets: Vec<Song> },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Song {
    path: String,
    mimeType: String,
    mediaType: Port,
    music: SongInfo,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SongInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    id: String,
    source: String,
    sourceHandle: Port,
    target: String,
    targetHandle: Input,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Input {
    In,
}

/// 编号会用作素材文件夹名，只接受标准写法的 UUID。
fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|value| value.hyphenated().to_string() == id)
}

fn pixels(size: &Option<String>) -> bool {
    size.as_ref().is_none_or(|value| {
        value
            .strip_suffix("px")
            .and_then(|number| number.parse::<f64>().ok())
            .is_some_and(|number| (1.0..=20000.0).contains(&number))
    })
}

/// 素材须在包内、位于本节点的文件夹，类型与端口和扩展名一致。
fn media(path: &str, mimeType: &str, port: Port, node: &str, assets: &HashSet<String>) -> bool {
    let family = match port {
        Port::Text => return false,
        Port::Image => "image/",
        Port::Audio => "audio/",
        Port::Video => "video/",
    };
    mimeType.starts_with(family)
        && path.starts_with(&format!("assets/{node}/"))
        && mediaExtension(mimeType).is_some_and(|extension| path.ends_with(&format!(".{extension}")))
        && assets.contains(path)
}

fn valid(node: &Node, assets: &HashSet<String>) -> bool {
    let port = node.kind.port();
    let file = |content: &Media| media(&content.url, &content.mimeType, port, &node.id, assets);
    uuid(&node.id)
        && node.serial > 0
        && node.colorIndex.is_none_or(|index| index < 12)
        && (1.0..=2.0).contains(&node.cardScale)
        && pixels(&node.style.width)
        && pixels(&node.style.height)
        && node.data.outputs.iter().all(|(name, output)| {
            *name == port
                && match output {
                    Output::Text(_) => port == Port::Text,
                    Output::Image(content) => port == Port::Image && file(content),
                    Output::Audio(content) => port == Port::Audio && file(content),
                    Output::Video(content) => port == Port::Video && file(content),
                }
        })
        && node.data.musicResult.as_ref().is_none_or(|Songs::Media { assets: songs }| {
            port == Port::Audio
                && songs.iter().all(|song| {
                    song.mediaType == Port::Audio
                        && media(&song.path, &song.mimeType, port, &node.id, assets)
                })
        })
}

/// 核对并重写工作台 JSON，`assets` 是包内全部素材路径。内容不合格时返回 `None`。
pub(super) fn rebuild(content: &[u8], assets: &HashSet<String>) -> Option<Vec<u8>> {
    let canvas: Canvas = serde_json::from_slice(content).ok()?;
    let mut nodes = HashSet::new();
    let mut edges = HashSet::new();
    let accepted = canvas.codaCanvas
        && canvas.viewport.zoom > 0.0
        && canvas
            .nodes
            .iter()
            .all(|node| valid(node, assets) && nodes.insert(node.id.as_str()))
        && canvas.edges.iter().all(|edge| {
            uuid(&edge.id)
                && edges.insert(edge.id.as_str())
                && nodes.contains(edge.source.as_str())
                && nodes.contains(edge.target.as_str())
        });
    accepted.then(|| serde_json::to_vec_pretty(&canvas).ok()).flatten()
}
