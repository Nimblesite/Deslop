class LIB_API Ticker : public Base {
public:
    explicit Ticker(int size) : size_(size) {}
    int next(int step) {
        size_ += step;
        if (size_ > 100) {
            size_ = 0;
        }
        return size_;
    }
private:
    int size_;
};
