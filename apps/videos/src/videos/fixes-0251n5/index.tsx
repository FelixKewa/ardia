import { fixesFilm } from "../../lib/fixes-film/Film";
import segments from "./segments.json";

const film = fixesFilm({ id: "fixes-0251n5", release: "0.2.51-nightly.5", before: "0.2.51-nightly.4", channel: "nightly", segments });

export const meta = film.meta;
export default film.Video;
