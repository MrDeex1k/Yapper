/** Plays a short entrance once. People who ask for less motion see the result straight away. */
export function animate(node: Element | null | undefined, frames: Keyframe[]) {
  if (!node || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  node.animate(frames, { duration: 190, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" });
}
