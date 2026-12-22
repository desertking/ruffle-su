import { expect } from "chai";
import { loadJsAPI, throwIfError } from "../utils.js";

describe("RufflePlayer animation loop", () => {
    loadJsAPI("/test_assets/example.swf");

    it("tolerates its animation frame callback being re-entered", async () => {
        const error = await browser.execute(async () => {
            const original = window.requestAnimationFrame.bind(window);
            let reentered = false;
            let error: string | null = null;
            window.requestAnimationFrame = (callback: FrameRequestCallback) => {
                if (!reentered) {
                    reentered = true;
                    try {
                        callback(performance.now());
                    } catch (e) {
                        error = String(e);
                    }
                }
                return original(callback);
            };
            await new Promise<number>(original);
            await new Promise<number>(original);
            window.requestAnimationFrame = original;
            return reentered
                ? error
                : "animation frame callback was not requested";
        });
        expect(error).to.equal(null);
        await throwIfError(browser);
    });

    it("does not run its animation frame callback after removal", async () => {
        await browser.execute(async () => {
            document.getElementById("ruffle-player")!.remove();
            await new Promise<number>(requestAnimationFrame);
            await new Promise<number>(requestAnimationFrame);
        });
        await throwIfError(browser);
    });
});
