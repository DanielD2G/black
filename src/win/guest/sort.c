// qsort as code of the program, so that its comparator runs like any other
// function: translated and without the dispatcher. It makes the comparisons and
// exchanges in the order that Microsoft documents, because programs see how
// equal elements end up. tools/build-guest makes sort.bin from this file.
typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef int Compare(const void *, const void *);

static int subtracts(const u8 *code, const int *data, u64 count);
static void sort_integers(int *data, u64 count);

static inline __attribute__((always_inline)) void swap(u8 *a, u8 *b, u64 width) {
    if (a == b)
        return;
    for (; width >= 8; width -= 8, a += 8, b += 8) {
        u64 x = *(u64 *)a;
        *(u64 *)a = *(u64 *)b;
        *(u64 *)b = x;
    }
    for (; width; --width, ++a, ++b) {
        u8 x = *a;
        *a = *b;
        *b = x;
    }
}

// The first function of the file, so that it starts at the first byte.
void entry(void *base, u64 count, u64 width, Compare *compare) {
    if (count < 2 || !width)
        return;
    if (width == 4 && subtracts((const u8 *)compare, base, count)) {
        sort_integers(base, count);
        return;
    }
    struct {
        u8 *low, *high;
    } left[64];
    u32 depth = 0;
    u8 *low = base, *high = low + width * (count - 1);
    for (;;) {
        const u64 size = (u64)(high - low) / width + 1;
        if (size <= 8) {
            for (; high > low; high -= width) {
                u8 *most = low;
                for (u8 *p = low + width; p <= high; p += width)
                    if (compare(p, most) > 0)
                        most = p;
                swap(most, high, width);
            }
        } else {
            u8 *middle = low + size / 2 * width;
            if (compare(low, middle) > 0)
                swap(low, middle, width);
            if (compare(low, high) > 0)
                swap(low, high, width);
            if (compare(middle, high) > 0)
                swap(middle, high, width);
            u8 *from = low, *to = high;
            for (;;) {
                if (middle > from)
                    do
                        from += width;
                    while (from < middle && compare(from, middle) <= 0);
                if (middle <= from)
                    do
                        from += width;
                    while (from <= high && compare(from, middle) <= 0);
                do
                    to -= width;
                while (to > middle && compare(to, middle) > 0);
                if (to < from)
                    break;
                swap(from, to, width);
                if (middle == to)
                    middle = from;
            }
            // Leave out what equals the middle element.
            to += width;
            if (middle < to)
                do
                    to -= width;
                while (to > middle && compare(to, middle) == 0);
            if (middle >= to)
                do
                    to -= width;
                while (to > low && compare(to, middle) == 0);
            // The larger part waits, so that few of them ever do.
            const int first = to - low >= high - from;
            if (first ? low < to : from < high) {
                left[depth].low = first ? low : from;
                left[depth++].high = first ? to : high;
            }
            if (first ? from < high : low < to) {
                low = first ? from : low;
                high = first ? high : to;
                continue;
            }
        }
        if (!depth--)
            return;
        low = left[depth].low;
        high = left[depth].high;
    }
}

// The comparator that only subtracts two integers: mov eax,[rcx]; sub eax,[rdx]; ret.
// Its answers are the plain order while no difference overflows.
static int subtracts(const u8 *code, const int *data, u64 count) {
    if (((__SIZE_TYPE__)code & 4095) > 4091 || *(const u32 *)code != 0x022b018b || code[4] != 0xc3)
        return 0;
    int low = data[0], high = data[0];
    for (u64 i = 1; i < count; ++i) {
        low = data[i] < low ? data[i] : low;
        high = data[i] > high ? data[i] : high;
    }
    return (long long)high - low <= 0x7fffffff;
}

static void sink(int *data, u64 at, u64 count) {
    const int value = data[at];
    for (u64 child; (child = 2 * at + 1) < count; at = child) {
        child += child + 1 < count && data[child] < data[child + 1];
        if (data[child] <= value)
            break;
        data[at] = data[child];
    }
    data[at] = value;
}

static void sort_integers(int *data, u64 count) {
    if (count <= 24) {
        for (u64 i = 1; i < count; ++i) {
            const int value = data[i];
            u64 at = i;
            for (; at && data[at - 1] > value; --at)
                data[at] = data[at - 1];
            data[at] = value;
        }
        return;
    }
    for (u64 i = count / 2; i--;)
        sink(data, i, count);
    while (--count) {
        const int top = data[0];
        data[0] = data[count];
        data[count] = top;
        sink(data, 0, count);
    }
}
