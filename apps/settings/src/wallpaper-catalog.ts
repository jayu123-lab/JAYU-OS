// Authorised gallery (assets/wallpapers/manifest distribution "ok" only).
// Previews are 400x225 crops from the repository's library; Windows receives
// the full-resolution original embedded in Settings native code.
import preview02 from "../../../assets/wallpapers/previews/02_Galaxia_purpura.jpg";
import preview04 from "../../../assets/wallpapers/previews/04_Reino_volcanico.jpg";
import preview08 from "../../../assets/wallpapers/previews/08_Santuario_de_la_selva.jpg";

export const WALLPAPERS = [
  { id: 2, preview: preview02 },
  { id: 4, preview: preview04 },
  { id: 8, preview: preview08 },
] as const;
