// The page itself: takes files in, and shows what worker.js says about them.

const byId = (id) => document.getElementById(id);

const picker = byId("picker");
const dropOverlay = byId("drop-overlay");
const rawToggle = byId("raw-toggle");

// --- Reading files ---

// Each file gets a worker of its own. Dropping another one cancels the one
// before it, and a file that crashes MediaInfo can't affect the next. One
// is always started ahead of time, as loading MediaInfo takes a moment.
let worker = startWorker();
let isWorkerUsed = false;

function startWorker() {
    const started = new Worker("worker.js");
    started.onmessage = ({ data }) => {
        if (started !== worker) {
            return;
        }
        if (data.fileTypes) {
            picker.accept = data.fileTypes;
        } else if (data.view) {
            show(data.view);
        } else if (data.isBroken) {
            showBroken();
        }
    };
    started.onerror = () => {
        if (started === worker) {
            showBroken();
        }
    };
    return started;
}

function open(file, isFolder = false) {
    if (isWorkerUsed) {
        worker.terminate();
        worker = startWorker();
    }
    isWorkerUsed = true;

    byId("start").hidden = true;
    byId("file").hidden = false;
    byId("file-name").replaceChildren(...breakable(file.name));
    document.title = `${file.name} - Video Info`;
    show({ summary: "Analyzing…", sections: [], text: "", problem: null });

    worker.postMessage({ file, isFolder });
}

// Part of the page is missing, most likely because the connection is.
function showBroken() {
    // Loading may well work the next time, so don't hold on to this one.
    isWorkerUsed = true;
    if (byId("file").hidden) {
        return;
    }
    show({
        summary: "",
        sections: [],
        text: "",
        problem: {
            headline: "MediaInfo couldn't be loaded.",
            detail: "Check your internet connection, then open the file again.",
            is_warning: false,
        },
    });
}

// --- Showing them ---

// Takes a `View` from web/src/lib.rs.
function show({ summary, sections, text, problem }) {
    byId("summary").textContent = summary;

    byId("problem").hidden = !problem;
    byId("problem").classList.toggle("warning", problem?.is_warning ?? false);
    byId("problem-headline").textContent = problem?.headline ?? "";
    byId("problem-detail").textContent = problem?.detail ?? "";

    byId("sections").replaceChildren(...sections.map(sectionElement));
    byId("raw").textContent = text;
    byId("copy-all").hidden = rawToggle.hidden = sections.length === 0;
    showRaw(isRaw());
}

function sectionElement({ title, rows }) {
    const section = byId("section-template").content.cloneNode(true);
    section.querySelector("h2").textContent = title;
    section.querySelector("dl").append(...rows.map(rowElement));
    return section;
}

function rowElement({ label, value }) {
    const row = byId("row-template").content.cloneNode(true).firstElementChild;
    const button = row.querySelector("button");
    row.querySelector("span").textContent = value;
    // The only thing a section has to say, like "None".
    if (!label) {
        row.querySelector("dt").remove();
        button.remove();
        return row;
    }

    row.querySelector("dt").textContent = label;
    button.setAttribute("aria-label", `Copy ${label}`);
    row.classList.add("can-copy");
    row.addEventListener("click", (event) => {
        if (isPlainClick(event)) {
            copy(value, button);
        }
    });
    return row;
}

// Letting go after dragging over text to select it is a click as well, just
// not in the place where the button was pressed.
let pressedAt = { clientX: 0, clientY: 0 };
addEventListener("pointerdown", (event) => (pressedAt = event));

function isPlainClick({ detail, clientX, clientY }) {
    const MAX_MOVEMENT = 3;
    const isFromKeyboard = detail === 0;
    const movement = Math.hypot(clientX - pressedAt.clientX, clientY - pressedAt.clientY);
    return isFromKeyboard || movement <= MAX_MOVEMENT;
}

// Lets a long file name wrap where a person would break it. Names like
// `Some.Movie.2024.1080p.mkv` have no spaces.
function breakable(name) {
    return name.split(/([._-])/).flatMap((part, index) =>
        // Every other part is the punctuation itself.
        index % 2 ? [part, document.createElement("wbr")] : [part],
    );
}

const isRaw = () => rawToggle.getAttribute("aria-pressed") === "true";

function showRaw(raw) {
    rawToggle.setAttribute("aria-pressed", raw);
    byId("raw").hidden = !raw || byId("raw").textContent === "";
    byId("sections").hidden = raw;
}

async function copy(text, button) {
    let result = "Copied";
    try {
        await navigator.clipboard.writeText(text);
    } catch {
        result = "Failed";
    }
    button.textContent = result;
    button.classList.add("copied");
    clearTimeout(button.timer);
    button.timer = setTimeout(() => {
        button.textContent = "Copy";
        button.classList.remove("copied");
    }, 1200);
}

// --- Taking them in ---

for (const button of document.querySelectorAll(".open")) {
    button.addEventListener("click", () => picker.click());
}

picker.addEventListener("change", () => {
    const [file] = picker.files;
    if (file) {
        open(file);
    }
    // Otherwise choosing the same file again wouldn't count as a change.
    picker.value = "";
});

const hasFiles = (event) => event.dataTransfer?.types.includes("Files");

// How many elements the files are over. Moving from one to another enters
// the new one first, so this only gets to 0 when they leave the page.
let dragDepth = 0;

function setDragDepth(depth) {
    dragDepth = Math.max(depth, 0);
    dropOverlay.hidden = dragDepth === 0;
}

addEventListener("dragenter", (event) => {
    if (hasFiles(event)) {
        setDragDepth(dragDepth + 1);
    }
});

addEventListener("dragleave", () => setDragDepth(dragDepth - 1));

// The whole page is a drop target. Without preventDefault the browser would
// leave it to play the file instead.
addEventListener("dragover", (event) => {
    if (hasFiles(event)) {
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
    }
});

addEventListener("drop", (event) => {
    setDragDepth(0);
    if (!hasFiles(event)) {
        return;
    }
    event.preventDefault();
    const [file] = event.dataTransfer.files;
    if (file) {
        const entry = event.dataTransfer.items[0]?.webkitGetAsEntry?.();
        open(file, entry?.isDirectory);
    }
});

rawToggle.addEventListener("click", () => showRaw(!isRaw()));
byId("copy-all").addEventListener("click", (event) => {
    copy(byId("raw").textContent, event.target);
});

addEventListener("keydown", (event) => {
    const key = event.key.toLowerCase();
    const hasCommand = event.metaKey || event.ctrlKey;
    if (key === "o" && hasCommand && !event.shiftKey && !event.altKey) {
        event.preventDefault();
        picker.click();
    } else if (key === "r" && !hasCommand && !event.altKey && !rawToggle.hidden) {
        showRaw(!isRaw());
    }
});
