// Reads one file with MediaInfo and describes it. In a worker, so that the
// page stays responsive however long that takes.

importScripts("MediaInfoWasm.js", "video-info-web.js");

const CHUNK_SIZE = 1024 * 1024;

// Made from web/src/lib.rs.
const { describe, describe_crash, describe_failure, file_types } = wasm_bindgen;

const loaded = Promise.all([
    MediaInfoLib(),
    wasm_bindgen({ module_or_path: "video-info-web_bg.wasm" }),
]);

loaded.then(
    () => postMessage({ fileTypes: file_types() }),
    () => postMessage({ isBroken: true }),
);

onmessage = async ({ data: { file, isFolder } }) => {
    const [library] = await loaded;
    postMessage({ view: JSON.parse(isFolder ? describe_failure("folder", "") : view(library, file)) });
};

function view(library, file) {
    try {
        return describe(file.name, file.size, read(library, file));
    } catch (error) {
        // The browser's own errors are about the file. Anything else comes
        // from inside MediaInfo.
        return error instanceof DOMException
            ? describe_failure(error.name, error.message)
            : describe_crash();
    }
}

// Returns MediaInfo's report on the file, as JSON. It asks for the parts it
// needs, so even a huge file is read in a moment.
function read(library, file) {
    const reader = new FileReaderSync();
    const mediaInfo = new library.MediaInfo();

    // The first two are the same as in src/libmediainfo.rs. It can't see
    // the file's name by itself here, and uses it to notice wrong ones.
    mediaInfo.Option("Output", "JSON");
    mediaInfo.Option("Complete", "1");
    mediaInfo.Option("File_FileName", file.name);
    mediaInfo.Option("File_IsSeekable", "1");

    const IS_FINISHED = 8;
    let offset = 0;
    mediaInfo.Open_Buffer_Init(file.size, offset);
    while (true) {
        const chunk = reader.readAsArrayBuffer(file.slice(offset, offset + CHUNK_SIZE));
        const state = mediaInfo.Open_Buffer_Continue(chunk);
        if (state & IS_FINISHED || chunk.byteLength === 0) {
            break;
        }

        const seekTo = mediaInfo.Open_Buffer_Continue_Goto_Get();
        if (seekTo === -1) {
            offset += chunk.byteLength;
        } else {
            offset = seekTo;
            mediaInfo.Open_Buffer_Init(file.size, offset);
        }
    }
    mediaInfo.Open_Buffer_Finalize();
    return mediaInfo.Inform();
}
