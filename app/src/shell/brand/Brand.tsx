import { Canvas, Path2D, View, type CanvasRenderingContext2D } from "nsh";
import { vanishWord } from "./art";
import { mark } from "./mark";

/** The finished mark, its 28 by 32 units scaled to the context's current transform. */
function drawMark(cx: CanvasRenderingContext2D) {
  cx.strokeStyle = mark.color;
  cx.fillStyle = mark.color;
  cx.lineWidth = mark.stroke;
  cx.lineCap = "round";
  cx.lineJoin = "round";
  cx.stroke(new Path2D(mark.path));
  for (const [x, y, radius] of mark.dots) {
    cx.beginPath();
    cx.arc(x, y, radius, 0, Math.PI * 2);
    cx.fill();
  }
}

// The word sits 34 units right of the mark's left edge, its baseline 25 units down.
const WORD_X = 34;
const WORD_BASELINE = 25;

/** The mark, or with `word` the mark and the name. `height` is the mark's height in points. */
export function Brand(props: { height?: number; word?: boolean; class?: string }) {
  const height = () => props.height ?? 18;
  const units = () => (props.word ? WORD_X + vanishWord.width : mark.width);
  return (
    <View class={props.class} accessible role="image" accessibilityLabel="Vanish">
      <Canvas
        style={{ width: (units() * height()) / mark.height, height: height() }}
        draw={(cx, size) => {
          const scale = size.height / mark.height;
          cx.scale(scale, scale);
          drawMark(cx);
          if (!props.word) return;
          cx.translate(WORD_X, WORD_BASELINE);
          cx.fillStyle = mark.paper;
          cx.fill(new Path2D(vanishWord.path));
        }}
      />
    </View>
  );
}
