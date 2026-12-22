import { loadJsAPI, throwIfError } from "../utils.js";

describe("RufflePlayer visibility", () => {
    loadJsAPI("/test_assets/example.swf");

    it("cancels the animation loop after a visible event without a preceding hidden event", async () => {
        await browser.execute(async () => {
            document.dispatchEvent(new Event("visibilitychange"));
            document.getElementById("ruffle-player")!.remove();
            await new Promise<number>(requestAnimationFrame);
        });
        await throwIfError(browser);
    });
});
