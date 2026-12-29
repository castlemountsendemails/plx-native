package com.beb.plxnative;

/** Run by build-firetv.yml with plain java: each screen's canvas and view, and where taps in it land. */
public class CanvasFitCheck {
    public static void main(String[] args) {
        check("stick", 1920, 1080, 1920, 1080, 1920, 1080);
        check("4K stick", 3840, 2160, 1920, 1080, 3840, 2160);
        check("Tab S9 FE", 2304, 1440, 1920, 1200, 2304, 1440);
        check("Tab A 8.0", 1280, 800, 1920, 1200, 1280, 800);
        check("S26+", 2340, 1080, 2340, 1080, 2340, 1080);
        check("half of the Tab S9 FE", 1152, 1440, 1920, 1080, 1152, 648);
        check("an upright window", 700, 1200, 1920, 1080, 700, 393);
        for (int height = 200; height < 1500; height++) {
            check("a wide window", 3600, height, 1920, 1080, -1, -1);
        }
        System.out.println("CanvasFitCheck: ok");
    }

    /** A view of -1 is not checked, and a height that makes 3600 screen-shaped is skipped. */
    private static void check(String device, int screenW, int screenH, int canvasW, int canvasH, int viewW, int viewH) {
        if (viewW < 0 && screenW * 10 <= screenH * 24) {
            return;
        }
        int[] canvas = CanvasFit.canvas(screenW, screenH);
        int[] view = CanvasFit.size(screenW, screenH);
        same(device + " canvas", new int[] {canvasW, canvasH}, canvas);
        if (viewW >= 0) {
            same(device + " view", new int[] {viewW, viewH}, view);
        }
        // RelativeLayout measures a second time with the first pass's width. A canvas that changed
        // between the two would lay out for ever.
        same(device + " canvas, second pass", canvas, CanvasFit.canvas(view[0], screenH));
        same(device + " view, second pass", view, CanvasFit.size(view[0], screenH));
        float[] scale = CanvasFit.touchScale(view[0], view[1], canvas[0], canvas[1]);
        for (float at : new float[] {0f, 0.25f, 0.5f, 1f}) {
            equal(device + " tap x at " + at, canvas[0] * at, view[0] * at * scale[0]);
            equal(device + " tap y at " + at, canvas[1] * at, view[1] * at * scale[1]);
        }
    }

    private static void same(String what, int[] expected, int[] actual) {
        equal(what + " width", expected[0], actual[0]);
        equal(what + " height", expected[1], actual[1]);
    }

    private static void equal(String what, float expected, float actual) {
        if (Math.abs(expected - actual) > 0.01f) {
            throw new AssertionError(what + ": expected " + expected + ", got " + actual);
        }
    }
}
