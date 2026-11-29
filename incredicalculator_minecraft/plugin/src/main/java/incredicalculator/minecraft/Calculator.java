package incredicalculator.minecraft;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.logging.Level;
import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.format.NamedTextColor;
import org.bukkit.Color;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.block.Block;
import org.bukkit.block.BlockFace;
import org.bukkit.block.data.BlockData;
import org.bukkit.block.data.Directional;
import org.bukkit.block.data.FaceAttachable;
import org.bukkit.entity.Display;
import org.bukkit.entity.TextDisplay;
import org.joml.Matrix4f;

/**
 * One calculator in the world: a screen on a wall, a desk of keys in front of
 * it, and the core running behind them.
 *
 * <p>Each key is a stained glass block. The key is pressed while that block
 * receives redstone power, from the button or lever built on top of it or
 * from anything a player wires up. Glass doesn't carry power, so a key
 * doesn't press its neighbors. {@code =} also has a pressure plate on the
 * floor, which powers the block under it.
 *
 * <p>Layout, in {@link Placement} block coordinates, for a player standing at
 * the origin and facing forward:
 *
 * <pre>
 *   forward 11      black wall, right -9..8, up 0..13; the screen covers
 *                   right -8..7, up 1..12 (16 x 12 blocks, 20 px per block)
 *   forward 7..2    the desk, right -2..1, six rows of four keys
 *   forward 2       the = pressure plate, right 3
 * </pre>
 */
final class Calculator {
    /** Keys with these names are held while powered; others are tapped. */
    private static final Set<String> HELD_KEYS = Set.of("shift", "super");

    /** Each key's spot on the desk, as {column, row} from the far left. */
    private static final Map<String, int[]> KEY_GRID = Map.ofEntries(
            Map.entry("backspace", new int[] {3, 0}),
            Map.entry("/", new int[] {3, 1}),
            Map.entry("7", new int[] {0, 2}),
            Map.entry("8", new int[] {1, 2}),
            Map.entry("9", new int[] {2, 2}),
            Map.entry("*", new int[] {3, 2}),
            Map.entry("4", new int[] {0, 3}),
            Map.entry("5", new int[] {1, 3}),
            Map.entry("6", new int[] {2, 3}),
            Map.entry("-", new int[] {3, 3}),
            Map.entry("1", new int[] {0, 4}),
            Map.entry("2", new int[] {1, 4}),
            Map.entry("3", new int[] {2, 4}),
            Map.entry("+", new int[] {3, 4}),
            Map.entry("shift", new int[] {0, 5}),
            Map.entry("0", new int[] {1, 5}),
            Map.entry("super", new int[] {2, 5}),
            Map.entry("=", new int[] {3, 5}));

    private static final int DESK_COLUMNS = 4;
    private static final int DESK_ROWS = 6;
    private static final int DESK_LEFT = -2;
    /** Forward position of the desk's nearest row. */
    private static final int DESK_NEAR = 2;
    private static final int PLATE_RIGHT = 3;
    private static final int PLATE_FORWARD = 2;

    private static final int WALL_FORWARD = 11;
    private static final int WALL_LEFT = -9;
    private static final int WALL_RIGHT = 8;
    private static final int WALL_TOP = 13;
    /** Point coordinates of the screen's top left corner. */
    private static final double SCREEN_LEFT = -8.5;
    private static final double SCREEN_TOP = 13;

    /** How often to update the shell when nothing is happening. */
    private static final long IDLE_UPDATE_MS = 1000;

    private record Input(Block block, int key, boolean held) {}

    private final IncredicalculatorPlugin plugin;
    private final Placement placement;
    private final ScreenRenderer renderer;
    private final List<Input> inputs = new ArrayList<>();
    private final List<TextDisplay> labels = new ArrayList<>();
    private final Set<Long> chunks = new HashSet<>();
    private final long startNanos = System.nanoTime();

    private WasmCore core;
    private boolean[] powered;
    private boolean[] heldDown;
    private final List<Integer> pendingTaps = new ArrayList<>();
    private boolean needUpdate = true;
    private boolean realtime;
    private boolean forceRender = true;
    private long lastUpdateMs = Long.MIN_VALUE / 2;
    private boolean crashed;

    Calculator(IncredicalculatorPlugin plugin, Placement placement) {
        this.plugin = plugin;
        this.placement = placement;
        Location topLeft = placement.point(SCREEN_LEFT, SCREEN_TOP, WALL_FORWARD - 0.5);
        renderer = new ScreenRenderer(topLeft, placement.facingBuilder(), plugin.palette());
    }

    Placement placement() {
        return placement;
    }

    /** Builds the wall, desk and plate, clearing the space in between. */
    void build() {
        Material air = Material.AIR;
        for (int fwd = 0; fwd <= WALL_FORWARD; fwd++) {
            for (int right = WALL_LEFT; right <= WALL_RIGHT; right++) {
                placement.block(right, -1, fwd).setType(Material.SMOOTH_STONE, false);
                for (int up = 0; up <= WALL_TOP; up++) {
                    Material material = fwd == WALL_FORWARD
                            ? Material.BLACK_CONCRETE
                            : fwd == 0 ? null : air;
                    if (material != null) {
                        placement.block(right, up, fwd).setType(material, false);
                    }
                }
            }
        }

        for (int column = 0; column < DESK_COLUMNS; column++) {
            for (int row = 0; row < DESK_ROWS; row++) {
                deskBlock(column, row).setType(Material.BLACK_CONCRETE, false);
            }
        }
        for (int key = 0; key < core().keyCount(); key++) {
            String name = core().name(key);
            int[] spot = KEY_GRID.get(name);
            if (spot == null) {
                continue;
            }
            Block block = deskBlock(spot[0], spot[1]);
            block.setType(keyGlass(name), false);
            Block above = block.getRelative(BlockFace.UP);
            BlockData control = (HELD_KEYS.contains(name) ? Material.LEVER : Material.STONE_BUTTON)
                    .createBlockData();
            ((FaceAttachable) control).setAttachedFace(FaceAttachable.AttachedFace.FLOOR);
            ((Directional) control).setFacing(placement.forward());
            above.setBlockData(control, false);
        }
        placement.block(PLATE_RIGHT, 0, PLATE_FORWARD).setType(Material.STONE_PRESSURE_PLATE, false);
    }

    /** Removes what {@link #build} made, apart from the floor. */
    void demolish() {
        for (int right = WALL_LEFT; right <= WALL_RIGHT; right++) {
            for (int up = 0; up <= WALL_TOP; up++) {
                placement.block(right, up, WALL_FORWARD).setType(Material.AIR, false);
            }
        }
        for (int column = 0; column < DESK_COLUMNS; column++) {
            for (int row = 0; row < DESK_ROWS; row++) {
                Block block = deskBlock(column, row);
                block.getRelative(BlockFace.UP).setType(Material.AIR, false);
                block.setType(Material.AIR, false);
            }
        }
        placement.block(PLATE_RIGHT, 0, PLATE_FORWARD).setType(Material.AIR, false);
    }

    /** Starts the core and puts up the entities; call once after loading or building. */
    void activate() {
        // Keep every chunk the calculator touches loaded, so it keeps running.
        for (int fwd = 0; fwd <= WALL_FORWARD; fwd++) {
            for (int right = WALL_LEFT; right <= WALL_RIGHT; right++) {
                Block corner = placement.block(right, 0, fwd);
                int chunkX = corner.getX() >> 4;
                int chunkZ = corner.getZ() >> 4;
                if (chunks.add(((long) chunkX << 32) | (chunkZ & 0xFFFFFFFFL))) {
                    placement.world().addPluginChunkTicket(chunkX, chunkZ, plugin);
                }
            }
        }
        restart();
    }

    /** Throws away the core's state and starts it again. */
    void restart() {
        core = newCore();
        crashed = false;
        realtime = false;
        needUpdate = true;
        forceRender = true;
        pendingTaps.clear();
        powered = null;
        renderer.clear();
        labels.forEach(TextDisplay::remove);
        labels.clear();

        inputs.clear();
        heldDown = new boolean[core.keyCount()];
        for (int key = 0; key < core.keyCount(); key++) {
            String name = core.name(key);
            int[] spot = KEY_GRID.get(name);
            if (spot == null) {
                continue;
            }
            boolean held = HELD_KEYS.contains(name);
            inputs.add(new Input(deskBlock(spot[0], spot[1]), key, held));
            if (name.equals("=")) {
                inputs.add(new Input(placement.block(PLATE_RIGHT, -1, PLATE_FORWARD), key, held));
            }
            addKeyLabels(key, name, spot);
        }
        Component plateLabel = Component.text("= ", NamedTextColor.WHITE)
                .append(Component.text("(stomp)", NamedTextColor.GRAY));
        labels.add(lyingLabel(plateLabel, PLATE_RIGHT, 0.02, PLATE_FORWARD - 0.95, 0.6f));
        Component title = Component.text("INCREDICALCULATOR", NamedTextColor.GOLD);
        // On the blank corner of the desk, columns 0-2 of rows 0-1.
        labels.add(lyingLabel(title, DESK_LEFT + 1, 1.02, deskForward(1) - 0.15, 0.55f));
    }

    /** Removes the entities and lets the chunks unload; the blocks stay. */
    void deactivate() {
        renderer.clear();
        labels.forEach(TextDisplay::remove);
        labels.clear();
        for (long chunk : chunks) {
            placement.world().removePluginChunkTicket((int) (chunk >> 32), (int) chunk, plugin);
        }
        chunks.clear();
    }

    void tick() {
        if (crashed) {
            return;
        }
        try {
            if (!renderer.intact()) {
                renderer.clear();
                forceRender = true;
            }
            boolean input = pollInputs();
            long now = (System.nanoTime() - startNanos) / 1_000_000;
            if (!(input || needUpdate || realtime || forceRender || now - lastUpdateMs >= IDLE_UPDATE_MS)) {
                return;
            }
            needUpdate = false;
            lastUpdateMs = now;
            int flags = core.update(now);
            realtime = (flags & WasmCore.UPDATE_WANTS_REALTIME) != 0;
            if ((flags & WasmCore.UPDATE_FRAME_CHANGED) != 0 || forceRender) {
                renderer.render(core.frame());
                forceRender = false;
            }
            // Taps are released after the shell has seen them pressed, and
            // the release needs an update of its own.
            if (!pendingTaps.isEmpty()) {
                for (int key : pendingTaps) {
                    core.key(key, false);
                }
                pendingTaps.clear();
                needUpdate = true;
            }
        } catch (RuntimeException e) {
            crashed = true;
            plugin.getLogger().log(Level.SEVERE, "[" + this + "] stopped; /calc reset restarts it", e);
        }
    }

    /** Sends key changes to the core; returns whether there were any. */
    private boolean pollInputs() {
        if (powered == null) {
            powered = new boolean[inputs.size()];
            for (int i = 0; i < inputs.size(); i++) {
                powered[i] = isPowered(inputs.get(i).block());
            }
            return false;
        }
        boolean changed = false;
        boolean[] held = new boolean[heldDown.length];
        for (int i = 0; i < inputs.size(); i++) {
            Input input = inputs.get(i);
            boolean now = isPowered(input.block());
            if (input.held()) {
                held[input.key()] |= now;
            } else if (now && !powered[i] && !pendingTaps.contains(input.key())) {
                core.key(input.key(), true);
                pendingTaps.add(input.key());
                changed = true;
            }
            powered[i] = now;
        }
        for (int key = 0; key < held.length; key++) {
            if (held[key] != heldDown[key]) {
                core.key(key, held[key]);
                heldDown[key] = held[key];
                changed = true;
            }
        }
        return changed;
    }

    private static boolean isPowered(Block block) {
        return block.isBlockIndirectlyPowered();
    }

    private WasmCore core() {
        if (core == null) {
            core = newCore();
        }
        return core;
    }

    private WasmCore newCore() {
        return new WasmCore(plugin.compiled(), message -> plugin.getLogger().info("[" + this + "] " + message));
    }

    private Block deskBlock(int column, int row) {
        return placement.block(DESK_LEFT + column, 0, deskForward(row));
    }

    private static int deskForward(int row) {
        return DESK_NEAR + (DESK_ROWS - 1 - row);
    }

    private static Material keyGlass(String name) {
        return switch (name) {
            case "backspace" -> Material.RED_STAINED_GLASS;
            case "/", "*", "-", "+" -> Material.ORANGE_STAINED_GLASS;
            case "=" -> Material.LIME_STAINED_GLASS;
            case "shift" -> Material.YELLOW_STAINED_GLASS;
            case "super" -> Material.CYAN_STAINED_GLASS;
            default -> Material.LIGHT_GRAY_STAINED_GLASS;
        };
    }

    /**
     * Labels lying on top of a key: its main legend at the edge nearest the
     * player, and its Shift and Super legends at the far edge.
     */
    private void addKeyLabels(int key, String name, int[] spot) {
        int right = DESK_LEFT + spot[0];
        int fwd = deskForward(spot[1]);
        String primary = switch (name) {
            case "shift" -> "Shift";
            case "super" -> "Super";
            default -> core.legend(key, 0);
        };
        labels.add(lyingLabel(Component.text(primary, NamedTextColor.WHITE), right, 1.02, fwd - 0.47, 1.1f));
        String shift = core.legend(key, 1);
        String super_ = core.legend(key, 2);
        if (!HELD_KEYS.contains(name) && (!shift.isEmpty() || !super_.isEmpty())) {
            Component modifiers = Component.text(shift, NamedTextColor.YELLOW)
                    .append(Component.text("  "))
                    .append(Component.text(super_, NamedTextColor.AQUA));
            labels.add(lyingLabel(modifiers, right, 1.02, fwd + 0.18, 0.5f));
        }
    }

    /**
     * Text lying face up, readable from behind the desk, with its bottom edge
     * centered on point {@code (a, b, c)}.
     */
    private TextDisplay lyingLabel(Component text, double a, double b, double c, float scale) {
        Location at = placement.point(a, b, c);
        Matrix4f transform = placement.lyingFaceUp().scale(scale);
        return placement.world().spawn(at, TextDisplay.class, entity -> {
            entity.setPersistent(false);
            entity.addScoreboardTag(IncredicalculatorPlugin.ENTITY_TAG);
            entity.text(text);
            entity.setBillboard(Display.Billboard.FIXED);
            entity.setDefaultBackground(false);
            entity.setBackgroundColor(Color.fromARGB(0, 0, 0, 0));
            entity.setShadowed(true);
            entity.setBrightness(new Display.Brightness(15, 15));
            entity.setTransformationMatrix(transform);
        });
    }

    /** Distance squared from a location to the player's spot when building. */
    double distanceSquared(Location location) {
        if (!location.getWorld().equals(placement.world())) {
            return Double.MAX_VALUE;
        }
        return location.distanceSquared(placement.point(0, 0, 0));
    }

    @Override
    public String toString() {
        return "calculator at " + placement.world().getName() + " " + placement.x() + " " + placement.y() + " "
                + placement.z();
    }
}
