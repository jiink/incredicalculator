package incredicalculator.minecraft;

import java.util.HashMap;
import java.util.Map;
import org.bukkit.Material;
import org.bukkit.block.data.BlockData;

/** Picks the solid block whose texture is closest to a color. */
final class BlockPalette {
    private record Entry(Material material, int r, int g, int b) {}

    // Average texture colors. Mostly concrete and terracotta, whose textures
    // are nearly flat, plus a few plain blocks to fill gaps.
    private static final Entry[] ENTRIES = {
        new Entry(Material.WHITE_CONCRETE, 207, 213, 214),
        new Entry(Material.ORANGE_CONCRETE, 224, 97, 1),
        new Entry(Material.MAGENTA_CONCRETE, 169, 48, 159),
        new Entry(Material.LIGHT_BLUE_CONCRETE, 36, 137, 199),
        new Entry(Material.YELLOW_CONCRETE, 241, 175, 21),
        new Entry(Material.LIME_CONCRETE, 94, 169, 25),
        new Entry(Material.PINK_CONCRETE, 214, 101, 143),
        new Entry(Material.GRAY_CONCRETE, 55, 58, 62),
        new Entry(Material.LIGHT_GRAY_CONCRETE, 125, 125, 115),
        new Entry(Material.CYAN_CONCRETE, 21, 119, 136),
        new Entry(Material.PURPLE_CONCRETE, 100, 32, 156),
        new Entry(Material.BLUE_CONCRETE, 45, 47, 143),
        new Entry(Material.BROWN_CONCRETE, 96, 60, 32),
        new Entry(Material.GREEN_CONCRETE, 73, 91, 36),
        new Entry(Material.RED_CONCRETE, 142, 33, 33),
        new Entry(Material.BLACK_CONCRETE, 8, 10, 15),
        new Entry(Material.TERRACOTTA, 152, 94, 68),
        new Entry(Material.WHITE_TERRACOTTA, 210, 178, 161),
        new Entry(Material.ORANGE_TERRACOTTA, 162, 84, 38),
        new Entry(Material.MAGENTA_TERRACOTTA, 150, 88, 109),
        new Entry(Material.LIGHT_BLUE_TERRACOTTA, 113, 109, 138),
        new Entry(Material.YELLOW_TERRACOTTA, 186, 133, 35),
        new Entry(Material.LIME_TERRACOTTA, 104, 118, 53),
        new Entry(Material.PINK_TERRACOTTA, 162, 78, 79),
        new Entry(Material.GRAY_TERRACOTTA, 58, 42, 36),
        new Entry(Material.LIGHT_GRAY_TERRACOTTA, 135, 107, 98),
        new Entry(Material.CYAN_TERRACOTTA, 87, 91, 91),
        new Entry(Material.PURPLE_TERRACOTTA, 118, 70, 86),
        new Entry(Material.BLUE_TERRACOTTA, 74, 60, 91),
        new Entry(Material.BROWN_TERRACOTTA, 77, 51, 36),
        new Entry(Material.GREEN_TERRACOTTA, 76, 83, 42),
        new Entry(Material.RED_TERRACOTTA, 143, 61, 47),
        new Entry(Material.BLACK_TERRACOTTA, 37, 23, 17),
        new Entry(Material.SMOOTH_QUARTZ, 236, 230, 223),
        new Entry(Material.SNOW_BLOCK, 249, 254, 254),
        new Entry(Material.IRON_BLOCK, 220, 220, 220),
        new Entry(Material.GOLD_BLOCK, 246, 208, 62),
        new Entry(Material.EMERALD_BLOCK, 42, 203, 88),
        new Entry(Material.DIAMOND_BLOCK, 98, 237, 228),
        new Entry(Material.LAPIS_BLOCK, 31, 67, 140),
        new Entry(Material.REDSTONE_BLOCK, 175, 24, 5),
        new Entry(Material.COAL_BLOCK, 16, 16, 16),
        new Entry(Material.SMOOTH_SANDSTONE, 224, 214, 170),
        new Entry(Material.SMOOTH_RED_SANDSTONE, 181, 98, 31),
        new Entry(Material.PURPUR_BLOCK, 170, 126, 170),
        new Entry(Material.DARK_PRISMARINE, 51, 91, 75),
        new Entry(Material.PACKED_ICE, 141, 180, 250),
        new Entry(Material.MOSS_BLOCK, 89, 110, 45),
        new Entry(Material.COPPER_BLOCK, 192, 107, 79),
    };

    private final Map<Integer, BlockData> cache = new HashMap<>();

    /** The closest block to {@code 0xRRGGBB}. */
    BlockData nearest(int rgb) {
        return cache.computeIfAbsent(rgb & 0xFFFFFF, BlockPalette::search);
    }

    private static BlockData search(int rgb) {
        int r = (rgb >> 16) & 0xFF;
        int g = (rgb >> 8) & 0xFF;
        int b = rgb & 0xFF;
        Entry best = ENTRIES[0];
        double bestDistance = Double.MAX_VALUE;
        for (Entry entry : ENTRIES) {
            // "Redmean" weighting: a cheap step closer to perceived difference
            // than plain RGB distance.
            double meanR = (r + entry.r) / 2.0;
            int dr = r - entry.r;
            int dg = g - entry.g;
            int db = b - entry.b;
            double distance = (2 + meanR / 256) * dr * dr + 4 * dg * dg + (2 + (255 - meanR) / 256) * db * db;
            if (distance < bestDistance) {
                bestDistance = distance;
                best = entry;
            }
        }
        return best.material.createBlockData();
    }
}
