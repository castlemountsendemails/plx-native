package com.beb.plxnative;

/** Fits the 1920x1080 canvas to a screen of any shape. No Android imports, so CanvasFitCheck runs on a plain JVM. */
final class CanvasFit {
    static final int WIDTH = 1920;
    static final int HEIGHT = 1080;

    private CanvasFit() {}

    /** The largest canvas-shaped {width, height} inside the space given. */
    static int[] size(int width, int height) {
        if ((long) width * HEIGHT <= (long) height * WIDTH) {
            return new int[] {width, (int) ((long) width * HEIGHT / WIDTH)};
        }
        return new int[] {(int) ((long) height * WIDTH / HEIGHT), height};
    }

    /** What a position in the view is multiplied by to give a canvas position, as {x, y}. */
    static float[] touchScale(int viewWidth, int viewHeight) {
        return new float[] {(float) WIDTH / viewWidth, (float) HEIGHT / viewHeight};
    }
}
