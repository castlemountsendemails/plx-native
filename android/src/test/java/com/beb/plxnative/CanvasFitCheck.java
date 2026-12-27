package com.beb.plxnative;

/** Run by build-firetv.yml with plain java: the canvas box on each device's screen, and where taps in it land. */
public class CanvasFitCheck {
    public static void main(String[] args) {
        check("stick", 1920, 1080, 1920, 1080);
        check("Tab S9 FE", 2304, 1440, 2304, 1296);
        check("Tab A 8.0", 1280, 800, 1280, 720);
        check("S26+", 2340, 1080, 1920, 1080);
        System.out.println("CanvasFitCheck: ok");
    }

    private static void check(String device, int screenW, int screenH, int viewW, int viewH) {
        int[] view = CanvasFit.size(screenW, screenH);
        equal(device + " width", viewW, view[0]);
        equal(device + " height", viewH, view[1]);
        // RelativeLayout measures a second time with the first pass's width.
        int[] again = CanvasFit.size(view[0], screenH);
        equal(device + " width, second pass", viewW, again[0]);
        equal(device + " height, second pass", viewH, again[1]);
        float[] scale = CanvasFit.touchScale(view[0], view[1]);
        for (float at : new float[] {0f, 0.25f, 0.5f, 1f}) {
            equal(device + " tap x at " + at, 1920 * at, viewW * at * scale[0]);
            equal(device + " tap y at " + at, 1080 * at, viewH * at * scale[1]);
        }
    }

    private static void equal(String what, float expected, float actual) {
        if (Math.abs(expected - actual) > 0.01f) {
            throw new AssertionError(what + ": expected " + expected + ", got " + actual);
        }
    }
}
