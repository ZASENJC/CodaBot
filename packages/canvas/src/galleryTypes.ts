// 画布列表的一项。宿主可以带上自己的字段，事件里原样交回。
export type GalleryItem = { id: string; name: string; detail: string; hint?: string };
// film 为幻灯片，grid 为瀑布流「排列」。
export type GalleryMode = "film" | "grid";
export type GalleryLabels = { noun: string; createHint: string; removeHint: string };
