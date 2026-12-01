extern int wcore_value(void);
extern int wcpp_value(void);
int main(void) { return wcore_value() == 7 && wcpp_value() == 35 ? 0 : 1; }
