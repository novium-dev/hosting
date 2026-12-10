/**
 * Logos for the software picker of templates with a software switcher
 * (Minecraft, Minecraft proxy, Bedrock, TeamSpeak). Keys are the software
 * names the backend sends, lowercased.
 */

const software = (file: string) =>
  `${import.meta.env.BASE_URL}software/${file}`;
const template = (file: string) =>
  `${import.meta.env.BASE_URL}templates/${file}`;

const LOGOS: Record<string, string> = {
  vanilla: software("vanilla.svg"),
  paper: software("paper.png"),
  purpur: software("purpur.png"),
  folia: software("folia.png"),
  canvas: software("canvas.png"),
  fabric: software("fabric.png"),
  quilt: software("quilt.png"),
  neoforge: software("neoforge.png"),
  forge: software("forge.jpg"),
  velocity: software("velocity.svg"),
  bungeecord: software("bungeecord.png"),
  "pocketmine-mp": software("pocketmine.png"),
  powernukkitx: software("powernukkitx.png"),
  "teamspeak 3": template("teamspeak.svg"),
  "teamspeak 6": template("teamspeak.svg"),
};

export function softwareLogo(name: string): string | null {
  return LOGOS[name.toLowerCase()] ?? null;
}
