//! 扫描页按采集顺序生成图片型 PDF，单次只解码一页。
#![allow(non_snake_case)]
use crate::error::DocError;
use image::{ImageDecoder, ImageReader, codecs::jpeg::JpegEncoder};
use lopdf::{Document, Object, Stream, dictionary};

pub fn scannedPages(pages: &[Vec<u8>]) -> Result<Vec<u8>, DocError> {
    if !(1..=20).contains(&pages.len())
        || pages.iter().map(Vec::len).sum::<usize>() > 32 * 1024 * 1024
    {
        return Err(DocError::bad("请选择 1 至 20 页图片，合计最多 32 MB"));
    }
    let invalid = || DocError::bad("无法读取扫描页，请检查图片尺寸和格式");
    let tooLarge = || DocError::tooLarge("扫描件超过 16 MB，请分批扫描");
    let mut document = Document::with_version("1.7");
    let parent = document.new_object_id();
    let mut children: Vec<Object> = Vec::new();
    let mut total = 0;
    for bytes in pages {
        let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| invalid())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(10000);
        limits.max_image_height = Some(10000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|_| invalid())?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 24_000_000 {
            return Err(invalid());
        }
        let orientation = decoder.orientation().map_err(|_| invalid())?;
        let mut pixels = image::DynamicImage::from_decoder(decoder).map_err(|_| invalid())?;
        pixels.apply_orientation(orientation);
        if pixels.width().max(pixels.height()) > 2300 {
            pixels = pixels.thumbnail(2300, 2300);
        }
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 86)
            .encode_image(&pixels.to_rgb8())
            .map_err(|_| invalid())?;
        total += jpeg.len();
        if total > 16 * 1024 * 1024 {
            return Err(tooLarge());
        }
        let image = document.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "ColorSpace" => "DeviceRGB",
                "Width" => pixels.width() as i64, "Height" => pixels.height() as i64,
                "Filter" => "DCTDecode", "BitsPerComponent" => 8
            },
            jpeg,
        ));
        let scale = 842.0 / pixels.width().max(pixels.height()) as f32;
        let (w, h) = (
            pixels.width() as f32 * scale,
            pixels.height() as f32 * scale,
        );
        let commands = format!("q\n{w:.4} 0 0 {h:.4} 0 0 cm\n/Photo Do\nQ\n");
        let stream = document.add_object(Stream::new(dictionary! {}, commands.into_bytes()));
        let page = document.add_object(dictionary! {
            "Type" => "Page", "Parent" => parent, "Contents" => stream,
            "MediaBox" => vec![0.into(),0.into(),w.into(),h.into()],
            "Resources" => dictionary! { "XObject" => dictionary! { "Photo" => image } }
        });
        children.push(page.into());
    }
    document.objects.insert(
        parent,
        dictionary! {
            "Type" => "Pages", "Count" => children.len() as i64, "Kids" => children
        }
        .into(),
    );
    let root = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    document.trailer.set("Root", root);
    let mut output = Vec::new();
    document
        .save_to(&mut output)
        .map_err(|_| DocError::bad("扫描件生成失败"))?;
    if output.len() > 16 * 1024 * 1024 {
        return Err(tooLarge());
    }
    Ok(output)
}
