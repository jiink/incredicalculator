package incredicalculator.minecraft;

import incredicalculator.minecraft.WasmCore.Bar;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.bukkit.Location;
import org.bukkit.block.data.BlockData;
import org.bukkit.entity.BlockDisplay;
import org.bukkit.entity.Display;
import org.joml.Matrix4f;

/**
 * Shows frames of {@link Bar}s as stretched {@code block_display} entities on
 * an upright screen. Entities are kept between frames: a bar that is in both
 * frames keeps its entity, and leftover entities are moved to new bars before
 * any are spawned.
 */
final class ScreenRenderer {
    /** Canvas pixels per block. */
    static final float PIXELS_PER_BLOCK = 20f;
    /** Gap between the screen's back wall and the background, in blocks. */
    private static final float BASE_OFFSET = 0.004f;
    /** Distance between drawing layers, in blocks. */
    private static final float LAYER_STEP = 0.004f;
    /** How thick each bar is, front to back, in blocks. */
    private static final float BAR_DEPTH = 0.002f;
    /** Hidden entities kept for reuse beyond this many are removed. */
    private static final int MAX_HIDDEN = 256;

    /** A bar as compared between frames: what it looks like, rounded. */
    private record Key(BlockData block, int x0, int y0, int x1, int y1, int thickness, int layer) {
        static Key of(Bar bar, BlockData block) {
            return new Key(
                    block,
                    Math.round(bar.x0() * 16),
                    Math.round(bar.y0() * 16),
                    Math.round(bar.x1() * 16),
                    Math.round(bar.y1() * 16),
                    Math.round(bar.thickness() * 16),
                    bar.layer());
        }
    }

    private static final Matrix4f HIDDEN = new Matrix4f().scale(0);

    private final Location topLeft;
    private final Matrix4f basis;
    private final BlockPalette palette;
    private Map<Key, ArrayDeque<BlockDisplay>> shown = new HashMap<>();
    private final ArrayDeque<BlockDisplay> hidden = new ArrayDeque<>();

    /**
     * @param topLeft the screen's top left corner, on the face of the wall
     *     behind it
     * @param basis maps x to the screen's right, y to its up and z out of it
     */
    ScreenRenderer(Location topLeft, Matrix4f basis, BlockPalette palette) {
        this.topLeft = topLeft;
        this.basis = basis;
        this.palette = palette;
    }

    void render(List<Bar> bars) {
        Map<Key, ArrayDeque<BlockDisplay>> next = new HashMap<>();
        List<Bar> unmatched = new ArrayList<>();
        List<Key> unmatchedKeys = new ArrayList<>();
        for (Bar bar : bars) {
            Key key = Key.of(bar, palette.nearest(bar.color()));
            BlockDisplay entity = poll(shown.get(key));
            if (entity != null) {
                next.computeIfAbsent(key, k -> new ArrayDeque<>()).add(entity);
            } else {
                unmatched.add(bar);
                unmatchedKeys.add(key);
            }
        }

        ArrayDeque<BlockDisplay> leftover = new ArrayDeque<>();
        for (ArrayDeque<BlockDisplay> entities : shown.values()) {
            leftover.addAll(entities);
        }

        for (int i = 0; i < unmatched.size(); i++) {
            Bar bar = unmatched.get(i);
            Key key = unmatchedKeys.get(i);
            Matrix4f transform = transform(bar);
            BlockDisplay entity = poll(leftover);
            if (entity == null) {
                entity = poll(hidden);
            }
            if (entity == null) {
                entity = spawn(key.block(), transform);
            } else {
                entity.setBlock(key.block());
                entity.setTransformationMatrix(transform);
            }
            next.computeIfAbsent(key, k -> new ArrayDeque<>()).add(entity);
        }

        for (BlockDisplay entity : leftover) {
            if (!entity.isValid()) {
                continue;
            }
            if (hidden.size() < MAX_HIDDEN) {
                entity.setTransformationMatrix(HIDDEN);
                hidden.add(entity);
            } else {
                entity.remove();
            }
        }
        shown = next;
    }

    /** Whether all shown entities still exist; they don't after a chunk unload. */
    boolean intact() {
        for (ArrayDeque<BlockDisplay> entities : shown.values()) {
            for (BlockDisplay entity : entities) {
                if (!entity.isValid()) {
                    return false;
                }
            }
        }
        return true;
    }

    /** Removes every entity. The next {@link #render} starts from scratch. */
    void clear() {
        for (ArrayDeque<BlockDisplay> entities : shown.values()) {
            entities.forEach(BlockDisplay::remove);
        }
        hidden.forEach(BlockDisplay::remove);
        shown = new HashMap<>();
        hidden.clear();
    }

    /** Takes the first entity that still exists, or null. */
    private static BlockDisplay poll(ArrayDeque<BlockDisplay> entities) {
        if (entities == null) {
            return null;
        }
        while (!entities.isEmpty()) {
            BlockDisplay entity = entities.poll();
            if (entity.isValid()) {
                return entity;
            }
        }
        return null;
    }

    private BlockDisplay spawn(BlockData block, Matrix4f transform) {
        return topLeft.getWorld().spawn(topLeft, BlockDisplay.class, entity -> {
            entity.setPersistent(false);
            entity.addScoreboardTag(IncredicalculatorPlugin.ENTITY_TAG);
            entity.setBrightness(new Display.Brightness(15, 15));
            entity.setInterpolationDuration(0);
            entity.setTeleportDuration(0);
            entity.setBlock(block);
            entity.setTransformationMatrix(transform);
        });
    }

    /** Maps the unit cube onto the bar, relative to {@link #topLeft}. */
    private Matrix4f transform(Bar bar) {
        float dx = bar.x1() - bar.x0();
        float dy = bar.y1() - bar.y0();
        float length = Math.max((float) Math.hypot(dx, dy), 0.05f);
        float centerX = (bar.x0() + bar.x1()) * 0.5f;
        float centerY = (bar.y0() + bar.y1()) * 0.5f;
        // Canvas y points down; the screen's y points up.
        float angle = (float) Math.atan2(-dy, dx);
        return new Matrix4f(basis)
                .translate(
                        centerX / PIXELS_PER_BLOCK,
                        -centerY / PIXELS_PER_BLOCK,
                        BASE_OFFSET + bar.layer() * LAYER_STEP)
                .rotateZ(angle)
                .scale(length / PIXELS_PER_BLOCK, bar.thickness() / PIXELS_PER_BLOCK, BAR_DEPTH)
                .translate(-0.5f, -0.5f, 0);
    }
}
