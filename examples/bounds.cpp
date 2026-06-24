// Traps with an out-of-bounds array access instead of reading past the array.
int main() {
    int a[3];
    a[0] = 1;
    return a[5];
}
