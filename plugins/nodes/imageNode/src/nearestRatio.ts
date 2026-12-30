export const commonRatios = ["1:1", "4:3", "3:4", "16:9", "9:16", "3:2", "2:3", "21:9", "2:1", "4:1"];

// 与给定宽高比最接近的比例，宽高比未知时取第一个。
export function nearestRatio(aspectRatio: number, ratios: string[]) {
  const numeric = ratios.map(value => ({ value, number: value.split(":").map(Number).reduce((width, height) => width / height) })).filter(item => Number.isFinite(item.number) && item.number > 0);
  return aspectRatio && numeric.length ? numeric.sort((left, right) => Math.abs(Math.log(left.number / aspectRatio)) - Math.abs(Math.log(right.number / aspectRatio)))[0]!.value : ratios[0]!;
}
