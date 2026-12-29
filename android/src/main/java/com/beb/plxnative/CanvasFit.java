package com.beb.plxnative;

/** Picks the canvas for a screen's shape. No Android imports, so CanvasFitCheck runs on a plain JVM. */
final class CanvasFit {
    /** The TV canvas: every other one is at least this wide and this tall. */
    static final int WIDTH = 1920;
    static final int HEIGHT = 1080;

    private CanvasFit() {}

    /**
     * The canvas {width, height} for the space given: its shape, between 16:10 and 24:10, with the
     * TV canvas just fitting inside. Any other shape (a split screen or pop-up window) gets the TV
     * canvas with bars.
     */
    static int[] canvas(int width, int height) {
        // RelativeLayout measures the TV-shaped box a second time, rounded down by up to a pixel.
        boolean tvShaped = Math.abs((long) width * HEIGHT - (long) height * WIDTH) < WIDTH;
        if (tvShaped || !isScreenShaped(width, height)) {
            return new int[] {WIDTH, HEIGHT};
        }
        double scale = Math.min((double) width / WIDTH, (double) height / HEIGHT);
        return new int[] {(int) Math.round(width / scale), (int) Math.round(height / scale)};
    }

    /** The view {width, height} the canvas is shown at: all of the space, or the TV-shaped box in it. */
    static int[] size(int width, int height) {
        if (isScreenShaped(width, height)) {
            return new int[] {width, height};
        }
        if ((long) width * HEIGHT <= (long) height * WIDTH) {
            return new int[] {width, (int) ((long) width * HEIGHT / WIDTH)};
        }
        return new int[] {(int) ((long) height * WIDTH / HEIGHT), height};
    }

    private static boolean isScreenShaped(int width, int height) {
        return (long) width * 10 >= (long) height * 16 && (long) width * 10 <= (long) height * 24;
    }

    /** What a position in the view is multiplied by to give a canvas position, as {x, y}. */
    static float[] touchScale(int viewWidth, int viewHeight, int canvasWidth, int canvasHeight) {
        return new float[] {(float) canvasWidth / viewWidth, (float) canvasHeight / viewHeight};
    }
}
