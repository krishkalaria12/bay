export function required<T>(value: T | undefined): T {
  if (value === undefined) throw new RangeError("Missing indexed value");
  return value;
}
