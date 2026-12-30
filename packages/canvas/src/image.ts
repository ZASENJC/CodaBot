// 图片生成的尺寸与比例取舍，桌面节点与 Web 共用。

// 像素尺寸已经决定比例，只留与它一致的。1K、2K 这类尺寸可以搭配任何比例。
export function imageRatios(ratios: string[], size: string) {
  if (!/^\d+x\d+$/.test(size)) return ratios;
  const [width, height] = size.split("x").map(Number);
  return ratios.filter(ratio => {
    const [ratioWidth, ratioHeight] = ratio.split(":").map(Number);
    return width! * ratioHeight! === height! * ratioWidth!;
  });
}

// 没选过，或当前模型不支持时，取最小的尺寸。
// ACT: 现有分辨率使用 K 单位；出现其他单位时再统一换算，未知名称排在数值选项之后。
export function defaultImageSize(sizes: string[], preferred = "") {
  if (sizes.includes(preferred)) return preferred;
  return sizes.toSorted((left, right) => (Number.parseFloat(left) || Infinity) - (Number.parseFloat(right) || Infinity))[0] ?? "";
}

export function defaultImageRatio(ratios: string[], preferred = "") {
  if (ratios.includes(preferred)) return preferred;
  return ratios.includes("16:9") ? "16:9" : ratios[0] ?? "";
}

// 按比例画出的小方框，长边 16 像素。
export function ratioShape(ratio: string) {
  const [width = 1, height = 1] = ratio.split(":").map(Number);
  return { width: `${16 * Math.min(width / height, 1)}px`, height: `${16 * Math.min(height / width, 1)}px` };
}
